//! The client engine: all protocol logic (SPEC §3–§11). `api::Client` is a thin async
//! wrapper that serializes access through one `tokio::sync::Mutex<Engine>`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use openmls::prelude::tls_codec::Deserialize as _;
use openmls::prelude::{
    BasicCredential, Capabilities, Ciphersuite, ContentType, Credential, CredentialWithKey, Extension,
    ExtensionType, Extensions, GroupContext, GroupId, KeyPackage, KeyPackageIn,
    LeafNodeIndex, LeafNodeParameters, MlsGroup, MlsGroupCreateConfig, MlsGroupJoinConfig,
    MlsMessageBodyIn, MlsMessageIn, MlsMessageOut, ProcessedMessageContent, ProcessedWelcome,
    Proposal, ProtocolVersion, PURE_CIPHERTEXT_WIRE_FORMAT_POLICY, RequiredCapabilitiesExtension,
    Sender, StagedCommit,
    StagedWelcome, UnknownExtension, Welcome,
};
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::OpenMlsProvider as _;
use openmls_traits::types::SignatureScheme;
use rainshadow_proto::app::{
    AppBody, AppMessage, ChannelAnnouncement, ChannelMeta, ChannelUpdate, NetworkSnapshot,
};
use rainshadow_proto::b64::B64;
use rainshadow_proto::chantag;
use rainshadow_proto::epoch::EpochWriter;
use rainshadow_proto::ids::{Fingerprint, MailboxId, MemberId, MsgId, Secret32, ServerNetId};
use rainshadow_proto::api::ServerInfo;
use rainshadow_proto::invite::{CreateLink, InviteLink};
use rainshadow_proto::recovery::{RecoveryAction, RecoverySeed};
use rainshadow_proto::kdf::{self, MailboxKeys};
use rainshadow_proto::label::{self, GroupLabel};
use rainshadow_proto::names;
use rainshadow_proto::seal;
use rainshadow_proto::wire::Payload;

use crate::api::{
    BufferId, BufferInfo, ChannelId, ChannelInfo, ChatLine, ClientConfig, ClientError, Event, HistoryTransfer,
    HistoryTransferState, InviteAdmittedInfo, LineKind, Member, NetworkId, NetworkInfo, Reaction, Result,
    ServerEntry,
};
use crate::policy::{self, Binding, Bound, CommitSummary, Committer, LeafId, Prop};
use crate::provider::RProvider;
use crate::treecheck;
use crate::store::{ChangeKind, 
    ChannelRec, GroupRec, Hist, InviteRec, Kind, MailboxCursor, NetworkRec, Paths,
    PendingJoin, QueryRec, ServerRec, State, StoredLine, StoredState, now_ms,
};
use crate::transport::{
    AppendOutcome, FetchPage, FetchedEntry, HttpTransport, Link, Scope, Transport, TransportError,
};

pub(crate) const CS: Ciphersuite = Ciphersuite::MLS_256_XWING_CHACHA20POLY1305_SHA256_Ed25519;
const KP_TARGET: u64 = 8;
const KP_LOW: u64 = 4;
const PREV_WINDOW_MS: u64 = 60_000;
const COMMIT_ATTEMPTS: usize = 5;
pub(crate) const FETCH_LIMIT: u32 = 100;
const KP_CHECK_MS: u64 = 30_000;
/// Max pages fetched from one mailbox per sync (a malicious server can't spin us).
const MAX_PAGES: usize = 50;
/// A channel/query sync first refreshes its network (identity binding) unless the network
/// was synced this recently.
const NET_FRESH_MS: u64 = 500;
/// Key packages tried per claim before giving up (skips planted/forged ones).
const KP_CLAIM_TRIES: usize = 4;
/// After a rotation, the previous generation's Welcome inbox is polled this long (SPEC §7.4).
const PREV_WELCOME_MS: u64 = 3_600_000;
/// How often a client asks the server about its write key (SPEC §7.4).
const KEY_CHECK_MS: u64 = 30_000;
/// Invite keys are registered on the server for this long (SPEC §7.2).
const INVITE_TTL_SECS: u64 = 7 * 24 * 3600;
/// Cascade (SPEC §7.4): wait this long after noticing a leaf that left the network, plus
/// `CASCADE_STEP_MS` per rank.
const CASCADE_FLOOR_MS: u64 = 10_000;
const CASCADE_STEP_MS: u64 = 5_000;

/// Capabilities of every leaf we make (group creation, KeyPackages, external joins): MLS
/// only admits leaves that support each GroupContext extension, here the group label. The
/// devices type is a flag, not an extension in use: this client handles several devices
/// per member (SPEC §3.2), which an inviter reads off a joiner's KeyPackage (§7.2). The
/// invite-only lock (§8.1a) is a GroupContext extension some channels carry.
fn capabilities(extra: &[ExtensionType]) -> Capabilities {
    let mut ext = vec![
        ExtensionType::Unknown(label::EXTENSION_TYPE),
        ExtensionType::Unknown(label::DEVICES_EXTENSION_TYPE),
        ExtensionType::Unknown(label::INVITE_ONLY_EXTENSION_TYPE),
    ];
    ext.extend_from_slice(extra);
    Capabilities::builder().extensions(ext).build()
}

/// Does this leaf's client handle several devices per member (SPEC §3.2)? Clients from
/// before devices don't advertise it; added to a network where members have several
/// devices, they would reject the second leaf and fork off.
fn device_capable(leaf: &openmls::prelude::LeafNode) -> bool {
    leaf.capabilities()
        .extensions()
        .contains(&ExtensionType::Unknown(label::DEVICES_EXTENSION_TYPE))
}

/// Can this leaf be in a channel that carries the invite-only lock (SPEC §8.1a)? Leaves
/// from clients before the lock, and this client's leaves made before it, can't.
fn lock_capable(leaf: &openmls::prelude::LeafNode) -> bool {
    leaf.capabilities()
        .extensions()
        .contains(&ExtensionType::Unknown(label::INVITE_ONLY_EXTENSION_TYPE))
}

/// Does the group carry the invite-only lock (SPEC §8.1a)?
fn invite_locked(ext: &Extensions<GroupContext>) -> bool {
    ext.unknown(label::INVITE_ONLY_EXTENSION_TYPE).is_some()
}

/// The GroupContext extensions of a channel with the invite-only lock set or lifted
/// (SPEC §8.1a): its label, unchanged, the lock if set, and the RequiredCapabilities that
/// MLS needs to accept a GroupContextExtensions proposal with non-default types. This is
/// the only form honest clients accept ([`prop_of`]), so it has one encoding.
fn lock_extensions(before: &Extensions<GroupContext>, lock: bool) -> Result<Extensions<GroupContext>> {
    let label = before
        .unknown(label::EXTENSION_TYPE)
        .ok_or_else(|| ClientError::Mls("group has no label".into()))?;
    let mut types = vec![ExtensionType::Unknown(label::EXTENSION_TYPE)];
    let mut exts = vec![Extension::Unknown(label::EXTENSION_TYPE, label.clone())];
    if lock {
        types.push(ExtensionType::Unknown(label::INVITE_ONLY_EXTENSION_TYPE));
        exts.push(Extension::Unknown(
            label::INVITE_ONLY_EXTENSION_TYPE,
            UnknownExtension(Vec::new()),
        ));
    }
    exts.push(Extension::RequiredCapabilities(RequiredCapabilitiesExtension::new(
        &types,
        &[],
        &[],
    )));
    Extensions::from_vec(exts).map_err(mls)
}

/// `label`: channels and queries carry one (SPEC §8.2); the network group doesn't.
fn create_config(label: Option<&GroupLabel>) -> Result<MlsGroupCreateConfig> {
    let mut b = MlsGroupCreateConfig::builder()
        .ciphersuite(CS)
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .use_ratchet_tree_extension(true)
        .max_past_epochs(3)
        .capabilities(capabilities(&[]));
    if let Some(l) = label {
        let ext = Extension::Unknown(label::EXTENSION_TYPE, UnknownExtension(l.encode()));
        b = b.with_group_context_extensions(Extensions::single(ext).map_err(mls)?);
    }
    Ok(b.build())
}

/// The group's label, if it has exactly one well-formed label extension.
fn group_label(ext: &Extensions<GroupContext>) -> Option<GroupLabel> {
    ext.unknown(label::EXTENSION_TYPE)
        .and_then(|u| GroupLabel::decode(&u.0).ok())
}

fn join_config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .use_ratchet_tree_extension(true)
        .max_past_epochs(3)
        .build()
}

/// Networks, channels and queries from another client protocol can't be used: their groups
/// lack (or have different) group labels, and their peers speak another wire format. Fail
/// with a clear message instead of misbehaving. State holding only servers is adopted.
fn check_protocol(state: &mut State) -> Result<()> {
    use rainshadow_proto::CLIENT_PROTOCOL;
    if state.protocol == CLIENT_PROTOCOL {
        return Ok(());
    }
    if state.networks.is_empty() && state.pending_joins.is_empty() {
        state.protocol = CLIENT_PROTOCOL;
        return Ok(());
    }
    let theirs = state.protocol.max(1);
    let how = if theirs < CLIENT_PROTOCOL {
        "an older rainshadow"
    } else {
        "a newer rainshadow"
    };
    Err(ClientError::Storage(format!(
        "this data dir was written by {how} (protocol v{theirs}; this one speaks \
         v{CLIENT_PROTOCOL}) and can't be used. Move it aside or choose another data dir, \
         then join your networks again with new invite links"
    )))
}

/// Local layout (`State::layout`): migrate an older one (channels keyed by name) in place;
/// refuse a newer one, like [`check_protocol`].
fn check_layout(paths: &Paths, state: &mut State) -> Result<()> {
    use crate::store::STATE_LAYOUT;
    if state.layout > STATE_LAYOUT {
        return Err(ClientError::Storage(format!(
            "this data dir was written by a newer rainshadow (storage layout {}; this one \
             knows {STATE_LAYOUT}). Use that version, or move the data dir aside",
            state.layout
        )));
    }
    if state.layout < STATE_LAYOUT {
        crate::store::migrate_layout(paths, state)?;
    }
    Ok(())
}

/// A channel record's ID. Every channel group we keep has a 16-byte group ID (we create
/// them so, and Welcomes and directory entries with other lengths are refused).
fn server_entry(s: &ServerRec) -> ServerEntry {
    ServerEntry {
        url: s.url.clone(),
        ttl_secs: s.ttl_secs,
        version: s.version.clone(),
    }
}

fn cid(c: &ChannelRec) -> ChannelId {
    ChannelId::from_slice(&c.group.group_id.0).unwrap_or(ChannelId([0; 16]))
}

/// Display names of a network's channels, in `n.channels` order: open `#name`, closed
/// `#name~tag` (SPEC §8.2a).
fn channel_displays(n: &NetworkRec) -> Vec<String> {
    let tags: Vec<Option<String>> = n
        .channels
        .iter()
        .map(|c| c.closed.then(|| chantag::channel_tag(&c.group.group_id.0)))
        .collect();
    let chans: Vec<chantag::Chan> = n
        .channels
        .iter()
        .zip(&tags)
        .map(|(c, t)| chantag::Chan {
            name: &c.name,
            tag: t.as_deref(),
        })
        .collect();
    chantag::display_names(&chans)
}

fn mls<E: std::fmt::Debug>(e: E) -> ClientError {
    ClientError::Mls(format!("{e:?}"))
}

fn member_id_of(c: &Credential) -> Option<MemberId> {
    BasicCredential::try_from(c.clone())
        .ok()
        .and_then(|b| MemberId::from_slice(b.identity()).ok())
}

fn member_ids(g: &MlsGroup) -> Vec<MemberId> {
    g.members().filter_map(|m| member_id_of(&m.credential)).collect()
}

/// How many people are in a group (a member has one leaf per device).
fn distinct_members(g: &MlsGroup) -> usize {
    let mut ids = member_ids(g);
    ids.sort();
    ids.dedup();
    ids.len()
}

fn leaf_id(c: &Credential, sig: &[u8]) -> Option<LeafId> {
    Some(LeafId {
        member: member_id_of(c)?,
        sig: sig.to_vec(),
    })
}

/// All leaves; a leaf without a parseable member ID gets an all-zero placeholder so it still
/// counts (and never matches a real member).
fn leaves(g: &MlsGroup) -> Vec<LeafId> {
    g.members()
        .map(|m| {
            leaf_id(&m.credential, &m.signature_key).unwrap_or(LeafId {
                member: MemberId([0; 16]),
                sig: m.signature_key.clone(),
            })
        })
        .collect()
}

fn leaf_at(g: &MlsGroup, idx: LeafNodeIndex) -> Option<LeafId> {
    let m = g.member_at(idx)?;
    leaf_id(&m.credential, &m.signature_key)
}

fn prop_of(before: &MlsGroup, p: &Proposal, proposer: Option<LeafId>) -> Result<Prop> {
    Ok(match p {
        Proposal::Add(a) => {
            let ln = a.key_package().leaf_node();
            Prop::Add(
                leaf_id(ln.credential(), ln.signature_key().as_slice())
                    .ok_or_else(|| ClientError::Mls("added leaf has no member id".into()))?,
            )
        }
        Proposal::Remove(r) => Prop::Remove {
            removed: leaf_at(before, r.removed())
                .ok_or_else(|| ClientError::Mls("remove of an unknown leaf".into()))?,
            proposer,
        },
        Proposal::SelfRemove => Prop::SelfRemove,
        Proposal::ExternalInit(_) => Prop::ExternalInit,
        Proposal::Update(_) => Prop::Forbidden("Update"),
        Proposal::PreSharedKey(_) => Prop::Forbidden("PSK"),
        Proposal::ReInit(_) => Prop::Forbidden("ReInit"),
        // Only the invite-only lock may change (SPEC §8.1a), in exactly the form
        // `lock_extensions` builds: the label stays byte-identical.
        Proposal::GroupContextExtensions(gce) => {
            let new = gce.extensions();
            let before = before.extensions();
            if before.unknown(label::EXTENSION_TYPE).is_none() {
                Prop::Forbidden("GroupContextExtensions")
            } else if lock_extensions(before, true).is_ok_and(|e| &e == new) {
                Prop::InviteOnly(true)
            } else if lock_extensions(before, false).is_ok_and(|e| &e == new) {
                Prop::InviteOnly(false)
            } else {
                Prop::Forbidden("GroupContextExtensions")
            }
        }
        _ => Prop::Forbidden("a custom proposal"),
    })
}

/// Summarize a staged commit for [`policy::check_commit`].
fn summarize(before: &MlsGroup, sc: &StagedCommit, sender: &Sender) -> Result<CommitSummary> {
    let path_leaf = sc
        .update_path_leaf_node()
        .map(|l| {
            leaf_id(l.credential(), l.signature_key().as_slice())
                .ok_or_else(|| ClientError::Mls("path leaf has no member id".into()))
        })
        .transpose()?;
    let committer = match sender {
        Sender::Member(i) => Committer::Member(
            leaf_at(before, *i).ok_or_else(|| ClientError::Mls("unknown committer".into()))?,
        ),
        Sender::NewMemberCommit => Committer::External(
            path_leaf
                .clone()
                .ok_or_else(|| ClientError::Mls("external commit without a path".into()))?,
        ),
        _ => return Err(ClientError::Mls("commit from an external sender".into())),
    };
    let mut props = Vec::new();
    for qp in sc.queued_proposals() {
        let proposer = match qp.sender() {
            Sender::Member(i) => Some(
                leaf_at(before, *i).ok_or_else(|| ClientError::Mls("unknown proposer".into()))?,
            ),
            Sender::NewMemberCommit => None,
            _ => return Err(ClientError::Mls("proposal from an external sender".into())),
        };
        props.push(prop_of(before, qp.proposal(), proposer)?);
    }
    Ok(CommitSummary {
        committer,
        props,
        path_leaf,
        members_before: leaves(before),
        locked_before: invite_locked(before.extensions()),
    })
}

/// (removed member, remover) for every Remove in a commit that someone other than the
/// removed member proposed (or committed inline). Self-removes, committed by whoever came
/// next, are left out: those members left on their own.
fn removals_by_others(before: &MlsGroup, sc: &StagedCommit, sender: &Sender) -> Vec<(MemberId, MemberId)> {
    let Ok(s) = summarize(before, sc, sender) else { return vec![] };
    let committer = match &s.committer {
        policy::Committer::Member(l) | policy::Committer::External(l) => l.member,
    };
    s.props
        .iter()
        .filter_map(|p| match p {
            policy::Prop::Remove { removed, proposer } => {
                let by = proposer.as_ref().map(|l| l.member).unwrap_or(committer);
                (by != removed.member).then_some((removed.member, by))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
fn leaf_of(g: &MlsGroup, m: &MemberId) -> Option<LeafNodeIndex> {
    g.members()
        .find(|x| member_id_of(&x.credential).as_ref() == Some(m))
        .map(|x| x.index)
}

/// The group's current epoch secret `E` (SPEC §4): its mailbox, seal key and signing keys
/// all come from it.
fn epoch_secret(g: &MlsGroup, p: &RProvider) -> Result<Secret32> {
    let s = g
        .export_secret(p.crypto(), kdf::EXPORTER_LABEL, b"", 32)
        .map_err(mls)?;
    let arr: [u8; 32] = s
        .as_slice()
        .try_into()
        .map_err(|_| ClientError::Mls("exporter length".into()))?;
    Ok(Secret32(arr))
}

/// The group's current epoch mailbox and everything it signs with.
fn epoch_keys_full(g: &MlsGroup, p: &RProvider) -> Result<rainshadow_proto::epoch::EpochKeys> {
    Ok(rainshadow_proto::epoch::EpochKeys::derive(epoch_secret(g, p)?.as_bytes()))
}

/// Whether a fetched epoch mailbox entry is an MLS commit for the group. The server
/// doesn't say (SPEC §6.2); the content type is in the clear inside the envelope, for
/// whoever holds the seal key. Junk counts as no commit.
fn is_commit(cur: &MailboxCursor, e: &FetchedEntry) -> bool {
    let Ok(Payload::Mls(bytes)) = seal::open(&cur.seal, &cur.mailbox, &e.sealed) else {
        return false;
    };
    parse_msg(&bytes)
        .and_then(|m| m.try_into_protocol_message().map_err(mls))
        .is_ok_and(|pm| pm.content_type() == ContentType::Commit)
}

/// A generation's network secret and write key, from the network group's current epoch
/// (SPEC §4, §7.4).
fn rotation_keys(g: &MlsGroup, p: &RProvider) -> Result<(Secret32, Secret32)> {
    let s = g
        .export_secret(p.crypto(), kdf::ROTATE_EXPORTER_LABEL, b"", 32)
        .map_err(mls)?;
    let arr: [u8; 32] = s
        .as_slice()
        .try_into()
        .map_err(|_| ClientError::Mls("exporter length".into()))?;
    Ok(kdf::rotation(&arr))
}

/// Does this network commit start a generation? Any removal, or a rekey (an update path
/// and no proposals). SPEC §7.4.
fn starts_generation(before: &MlsGroup, sc: &StagedCommit, sender: &Sender) -> bool {
    let Ok(s) = summarize(before, sc, sender) else { return false };
    let removes = s
        .props
        .iter()
        .any(|p| matches!(p, policy::Prop::Remove { .. } | policy::Prop::SelfRemove));
    removes || (s.props.is_empty() && s.path_leaf.is_some())
}

fn parse_msg(bytes: &[u8]) -> Result<MlsMessageIn> {
    MlsMessageIn::tls_deserialize(&mut &bytes[..]).map_err(mls)
}

fn to_bytes(m: &MlsMessageOut) -> Result<Vec<u8>> {
    m.to_bytes().map_err(mls)
}

fn short_hex(m: &MemberId) -> String {
    m.to_hex()[..8].to_string()
}

/// Which MLS group a buffer maps to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GroupRef {
    Network(NetworkId),
    Channel(NetworkId, ChannelId),
    Query(NetworkId, MemberId),
    /// My own devices on a network (SPEC §3.2). No buffer of its own: notices go to the
    /// network buffer.
    Devices(NetworkId),
}

impl GroupRef {
    fn net(&self) -> NetworkId {
        match self {
            GroupRef::Network(n)
            | GroupRef::Channel(n, _)
            | GroupRef::Query(n, _)
            | GroupRef::Devices(n) => *n,
        }
    }
    fn buffer(&self) -> BufferId {
        match self {
            GroupRef::Network(n) | GroupRef::Devices(n) => BufferId::Network(*n),
            GroupRef::Channel(n, c) => BufferId::Channel {
                network: *n,
                id: *c,
            },
            GroupRef::Query(n, p) => BufferId::Query {
                network: *n,
                peer: *p,
            },
        }
    }
    fn from_buffer(b: &BufferId) -> Result<Self> {
        Ok(match b {
            BufferId::Status => return Err(ClientError::NoSuchBuffer),
            BufferId::Network(n) => GroupRef::Network(*n),
            BufferId::Channel { network, id: group } => GroupRef::Channel(*network, *group),
            BufferId::Query { network, peer } => GroupRef::Query(*network, *peer),
        })
    }
}

enum Outcome {
    Normal,
    /// To the epoch with this secret.
    Advanced(Secret32),
    Removed,
    /// Undecryptable, malformed or unauthorized: ignored (SPEC §8.4a). Never an error
    /// event, since anyone holding a mailbox's seal key can append junk.
    Invalid(String),
}

pub(crate) struct Engine {
    pub cfg: ClientConfig,
    paths: Paths,
    provider: RProvider,
    state: State,
    hist: HashMap<BufferId, Hist>,
    transports: HashMap<String, Arc<dyn Transport>>,
    /// Per network: when the network log was last read to its end (ms, a lower bound on
    /// the fetch time). Channel commits are judged only against a network log read after
    /// their page was fetched (SPEC §8.5).
    net_seen: HashMap<NetworkId, u64>,
    /// Cascade (SPEC §7.4): channel group ID → when I first saw a leaf in it that is no
    /// longer a network member.
    cascade_seen: HashMap<Vec<u8>, u64>,
    /// When the poller's prefetch started and ended (ms): bounds on prefetched pages'
    /// fetch times.
    pub(crate) prefetch_window: (u64, u64),
    events: Vec<Event>,
    dirty: bool,
    prev_errors: HashSet<String>,
    cur_errors: HashSet<String>,
    /// When each network group was last synced (ms), so channel syncs refresh the
    /// identity binding first without refetching it for every channel.
    net_synced: HashMap<NetworkId, u64>,
    /// C1: first pages fetched by the poller *without* the engine lock, keyed by
    /// (mailbox, after). Poll-path fetches consume these instead of doing I/O under the
    /// lock; cleared at the end of every poll pass.
    prefetch: HashMap<(MailboxId, u64), std::result::Result<FetchPage, TransportError>>,
    /// Reachability per server URL (absent = assumed reachable). See `outbox.rs`.
    pub(crate) conn: HashMap<String, outbox::ConnState>,
    /// URL of the server most recently used for I/O, so a command's network failure can
    /// be attributed to it (`offline_map`).
    pub(crate) last_url: Option<String>,
    /// Own message ids being applied right now as queued (outbox): their line is stored
    /// as Pending instead of Sent. See `queue_app`.
    pub(crate) queue_mark: HashSet<MsgId>,
    /// C5: exclusive lock on `<data_dir>/lock`, held for the engine's lifetime.
    _lock: std::fs::File,
    /// Phase R local-only state (`local.json`, see `local.rs`).
    pub(crate) local: local::LocalState,
    pub(crate) local_dirty: bool,
    /// C21: when the server accepted my messages whose line isn't pushed yet, and the roster
    /// key they were sealed for (cleared with every batch of events).
    pub(crate) sent_pending: HashMap<MsgId, (u64, String)>,
    /// C21: the roster key of the application message being applied, while it is: set only
    /// when it was sealed in the group's current epoch, whose members are then known exactly.
    pub(crate) arriving_roster: Option<String>,
    /// C16: my own kick reasons, by kicked member, for the seam of the commit being made.
    pub(crate) kick_reasons: HashMap<MemberId, String>,
    /// Where wakes go (SPEC §8.9): `cfg.wake_sink` or HTTP.
    pub(crate) wake_sink: Arc<dyn crate::push::WakeSink>,
    /// When the last wake for each cap (by `cap_ref`) is due to go out, so a device's
    /// wakes in one conversation leave in the order the messages were sent despite the
    /// random delay before each.
    pub(crate) wake_order: std::sync::Mutex<HashMap<[u8; 16], tokio::time::Instant>>,
    /// SPEC §3.2: group ID → when I first saw one of my devices missing from it (and
    /// `devices:<network group>` → when I first had siblings but no devices group).
    pub(crate) sweep_seen: HashMap<Vec<u8>, u64>,
    /// `Parted` from my other devices, acted on after the pass.
    pub(crate) pending_parts: Vec<(NetworkId, rainshadow_proto::app::SyncBuffer)>,
    /// History requests from my other devices, to answer after the pass (SPEC §8.10).
    pub(crate) history_asks: Vec<devsync::HistoryAsk>,
    /// Where each of my devices stands with history from this one, this run
    /// (`Event::HistoryTransfer`); one entry per network and device.
    pub(crate) history_out: Vec<HistoryTransfer>,
    /// Networks where one of my devices just said its name and hasn't heard mine: I say
    /// it after the pass. `named_to` holds the devices already answered (this run), so two
    /// devices don't answer each other forever.
    pub(crate) names_owed: Vec<NetworkId>,
    /// Networks whose channel layout changed here, to tell my other devices (SPEC §8.10).
    pub(crate) layout_out: Vec<NetworkId>,
    /// My network order changed here: tell my other devices.
    pub(crate) order_out: bool,
    /// Each network's channel places (section, sort) as last told to the UI.
    pub(crate) places_seen: HashMap<NetworkId, Vec<(ChannelId, Option<String>, u32)>>,
    pub(crate) named_to: HashSet<Vec<u8>>,
    /// History bundles to fetch.
    pub(crate) history_gets: Vec<devsync::HistoryGet>,
    /// Hooks whose entries reach a channel of mine that doesn't have them (it missed the
    /// announcement), this run: when I last asked the channel for them (0: not yet).
    pub(crate) hook_unknown: HashMap<(NetworkId, ChannelId, rainshadow_proto::hook::HookId), u64>,
    /// My `/device history` requests not yet answered, this run: where to say how each went.
    pub(crate) history_waits: Vec<devsync::HistoryWait>,
    /// Read positions and thread marks to tell my other devices, by buffer (SPEC §8.10).
    pub(crate) read_out: HashMap<BufferId, rainshadow_proto::app::ReadMark>,
    pub(crate) thread_out: HashMap<(BufferId, MsgId), rainshadow_proto::app::ThreadSync>,
    /// Account-wide devices (SPEC §3.2): offers, KeyPackages and Welcomes from my other
    /// devices, acted on after the pass: (the devices group they came in, sender key, body).
    pub(crate) account_in: Vec<(NetworkId, Vec<u8>, AppBody)>,
    /// (network group ID, device ID) → when I last offered that network to that device.
    pub(crate) offered: HashMap<([u8; 16], [u8; 16]), u64>,
    /// Account recovery (SPEC §3.3): the recovery key, for a while after it was typed, so
    /// a removal that spans several networks (or several recoveries) asks for it once.
    pub(crate) recovery_cache: Option<(RecoverySeed, u64)>,
    /// The push rosters last announced with `Event::PushKeysChanged` (SPEC §8.9), this run.
    pub(crate) push_rosters_seen: Option<Vec<crate::push::PushRoster>>,
    /// Bots' activity lines (SPEC §8.13), by buffer and bot. Memory only.
    pub(crate) activity: HashMap<(BufferId, MemberId), activity::ActivityState>,
    /// Test hook (adversarial tests): skip the StateSnapshot after the next network add.
    #[cfg(test)]
    pub(crate) t_skip_snapshot: bool,
    /// Test hook: act like a client from before devices, which adds leaves without the
    /// device capability (SPEC §7.2).
    #[cfg(test)]
    pub(crate) t_admit_pre_devices: bool,
}

/// What a Welcome into a network group comes with (`adopt_network_welcome`).
struct NetworkJoin {
    server_url: String,
    server_net: ServerNetId,
    member: MemberId,
    sig_pub: B64,
    nick: String,
    name: String,
    /// The member whose `StateSnapshot` I take.
    inviter: MemberId,
    /// Another device of mine added this one (SPEC §3.2): its fingerprint.
    device: Option<Fingerprint>,
    /// A recovery (SPEC §3.3): I come back as `member` with every other device of mine gone.
    recover: bool,
}

impl Engine {
    // ===================================================================================
    // lifecycle / persistence
    // ===================================================================================

    pub fn open(cfg: ClientConfig) -> Result<Self> {
        crate::store::ensure_private_dir(&cfg.data_dir)?;
        let lock = crate::store::lock_data_dir(&cfg.data_dir)?;
        // SPEC §9.1: finish or undo an interrupted encrypt/decrypt, then check the key.
        crate::atrest::recover(&cfg.data_dir)?;
        crate::atrest::check_key(&cfg.data_dir, cfg.data_key.as_ref())?;
        // #28: not rolled back, and not a plaintext dir planted where an encrypted one was.
        let rollback = match &cfg.data_key {
            Some(k) => Some(std::sync::Mutex::new(crate::atrest::Rollback::open(
                &cfg.data_dir,
                k,
                cfg.at_rest_anchor.clone(),
            )?)),
            None => {
                crate::atrest::check_plaintext(&cfg.data_dir, cfg.at_rest_anchor.as_deref())?;
                None
            }
        };
        let paths = Paths {
            dir: cfg.data_dir.clone(),
            key: cfg.data_key.clone(),
            poisoned: false,
            rollback,
        };
        let provider = RProvider::load(paths.read(crate::store::OPENMLS_FILE)?.as_deref().map(|v| &v[..]))?;
        let mut state = paths.load_state()?;
        check_protocol(&mut state)?;
        check_layout(&paths, &mut state)?;
        let mut dirty = false;
        if state.device_id.is_none() {
            // SPEC §3.2: who this device is to my other devices, across networks.
            let mut id = [0u8; 16];
            id.copy_from_slice(&MemberId::random().0);
            state.device_id = Some(id);
            dirty = true;
        }
        let (local, local_err) = local::load(&paths);
        // An unreadable local.json (corrupt, or plaintext inside an encrypted dir) is
        // replaced by the empty state it was read as at the next save, so it doesn't stay
        // on disk as it is.
        let local_bad = local_err.is_some();
        let events = local_err
            .map(|text| vec![Event::Error { buffer: None, text }])
            .unwrap_or_default();
        let wake_sink = cfg
            .wake_sink
            .clone()
            .unwrap_or_else(|| Arc::new(crate::push::HttpWakeSink::default()));
        let mut engine = Self {
            cfg,
            wake_sink,
            wake_order: std::sync::Mutex::new(HashMap::new()),
            paths,
            provider,
            state,
            hist: HashMap::new(),
            transports: HashMap::new(),
            net_seen: HashMap::new(),
            cascade_seen: HashMap::new(),
            prefetch_window: (0, 0),
            events,
            dirty,
            prev_errors: HashSet::new(),
            cur_errors: HashSet::new(),
            net_synced: HashMap::new(),
            prefetch: HashMap::new(),
            conn: HashMap::new(),
            last_url: None,
            queue_mark: HashSet::new(),
            _lock: lock,
            local,
            local_dirty: local_bad,
            sent_pending: HashMap::new(),
            arriving_roster: None,
            kick_reasons: HashMap::new(),
            sweep_seen: HashMap::new(),
            pending_parts: Vec::new(),
            history_asks: Vec::new(),
            history_out: Vec::new(),
            names_owed: Vec::new(),
            layout_out: Vec::new(),
            order_out: false,
            places_seen: HashMap::new(),
            named_to: HashSet::new(),
            history_gets: Vec::new(),
            history_waits: Vec::new(),
            hook_unknown: HashMap::new(),
            read_out: HashMap::new(),
            thread_out: HashMap::new(),
            account_in: Vec::new(),
            offered: HashMap::new(),
            activity: HashMap::new(),
            #[cfg(test)]
            t_skip_snapshot: false,
            #[cfg(test)]
            t_admit_pre_devices: false,
            recovery_cache: None,
            push_rosters_seen: None,
        };
        engine.adopt_signed_epochs();
        Ok(engine)
    }

    /// State saved by a release before signed epoch mailboxes (SPEC §6.7): every group's
    /// current epoch mailbox has the old ID and no signing keys. The MLS group is at that
    /// epoch, so derive the new mailbox from it, and keep the old one as `legacy`, read to
    /// its end on the next sync. Open channels' join slots get the new join info too.
    fn adopt_signed_epochs(&mut self) {
        let mut changed = false;
        for i in 0..self.state.networks.len() {
            let n = &self.state.networks[i];
            let mut gids: Vec<Vec<u8>> = vec![n.group.group_id.0.clone()];
            gids.extend(n.devices.iter().map(|d| d.group_id.0.clone()));
            gids.extend(n.channels.iter().map(|c| c.group.group_id.0.clone()));
            gids.extend(n.queries.iter().map(|q| q.group.group_id.0.clone()));
            let mut any = false;
            for gid in gids {
                let Ok(group) = self.load_group(&gid) else { continue };
                let Ok(secret) = epoch_secret(&group, &self.provider) else { continue };
                let n = &mut self.state.networks[i];
                let rec = std::iter::once(&mut n.group)
                    .chain(n.devices.iter_mut())
                    .chain(n.channels.iter_mut().map(|c| &mut c.group))
                    .chain(n.queries.iter_mut().map(|q| &mut q.group))
                    .find(|r| r.group_id.0 == gid);
                if let Some(rec) = rec
                    && rec.cur.epoch.is_none()
                {
                    let old = std::mem::replace(&mut rec.cur, MailboxCursor::for_epoch(secret));
                    rec.legacy = Some(old);
                    any = true;
                }
            }
            if any {
                self.state.networks[i].republish_joins = true;
                changed = true;
            }
        }
        if changed {
            tracing::info!(target: "rainshadow", "moved groups to signed epoch mailboxes");
            self.dirty = true;
        }
    }

    pub fn save(&mut self) -> Result<()> {
        if self.dirty {
            self.paths.save_state(&self.state)?;
            self.paths.write(crate::store::OPENMLS_FILE, &self.provider.snapshot()?)?;
            self.dirty = false;
        }
        self.paths.save_histories(&mut self.hist)?;
        self.save_local()?;
        self.paths.flush()
    }

    /// The UI's note ([`crate::store::UI_STATE_FILE`]), through the rollback counters like
    /// every other private file (#28): a rolled-back one is refused, not read.
    pub fn ui_state(&mut self) -> Result<Option<Vec<u8>>> {
        Ok(self.paths.read(crate::store::UI_STATE_FILE)?.map(|z| z.to_vec()))
    }

    pub fn set_ui_state(&mut self, bytes: &[u8]) -> Result<()> {
        self.paths.write(crate::store::UI_STATE_FILE, bytes)?;
        self.paths.flush()
    }

    /// Save, reporting failures as events instead of returning them.
    pub fn save_or_report(&mut self) {
        if let Err(e) = self.save() {
            self.events.push(Event::Error {
                buffer: None,
                text: format!("saving state: {e}"),
            });
        }
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        self.sent_pending.clear();
        std::mem::take(&mut self.events)
    }

    fn emit(&mut self, e: Event) {
        // C2: a new line or topic changes the buffer's sidebar state; follow with
        // BufferUpdated so UIs never have to re-query `buffers()`.
        let follow = match &e {
            Event::Line(l) => Some(l.buffer.clone()),
            Event::Topic { buffer, .. } => Some(buffer.clone()),
            _ => None,
        };
        // A channel that came, went, was renamed or regrouped can move the others in the
        // sidebar (SPEC §8.10): tell the UI about each one that moved.
        let places = match &e {
            Event::BufferOpened(i) | Event::BufferUpdated(i) | Event::BufferRenamed { to: i, .. } => {
                matches!(i.id, BufferId::Channel { .. }).then(|| i.id.network()).flatten()
            }
            Event::BufferClosed(BufferId::Channel { network, .. }) => Some(*network),
            Event::DirectoryChanged(n) => Some(*n),
            _ => None,
        };
        self.events.push(e);
        if let Some(b) = follow
            && let Some(info) = self.buffer_info(&b)
        {
            self.events.push(Event::BufferUpdated(info));
        }
        if let Some(net) = places {
            self.refresh_places(net);
        }
    }

    fn report(&mut self, buffer: Option<BufferId>, e: &ClientError) {
        // Unreachable servers are reported once, as Event::Connectivity, not per mailbox.
        if outbox::is_unavailable_err(e) {
            if let Some(u) = self.last_url.clone() {
                self.mark_offline(&u);
            }
            return;
        }
        let text = e.to_string();
        // Server-level errors (a refused write key, …) are the same for every buffer on that
        // server: report them once, not once per buffer.
        let (buffer, key) = match e {
            ClientError::Transport(_) => (
                None,
                format!("{}|{text}", self.last_url.as_deref().unwrap_or("")),
            ),
            _ => (buffer.clone(), format!("{buffer:?}|{text}")),
        };
        if !self.prev_errors.contains(&key) && !self.cur_errors.contains(&key) {
            self.emit(Event::Error { buffer, text });
        }
        self.cur_errors.insert(key);
    }

    // ===================================================================================
    // lookups
    // ===================================================================================

    fn net_idx(&self, id: NetworkId) -> Result<usize> {
        self.state
            .networks
            .iter()
            .position(|n| NetworkId::from(n.id) == id)
            .ok_or(ClientError::NoSuchNetwork)
    }

    fn net(&self, id: NetworkId) -> Result<&NetworkRec> {
        Ok(&self.state.networks[self.net_idx(id)?])
    }

    fn net_mut(&mut self, id: NetworkId) -> Result<&mut NetworkRec> {
        let i = self.net_idx(id)?;
        Ok(&mut self.state.networks[i])
    }

    fn grec(&self, g: &GroupRef) -> Result<&GroupRec> {
        let n = self.net(g.net())?;
        match g {
            GroupRef::Network(_) => Ok(&n.group),
            GroupRef::Devices(_) => n.devices.as_ref().ok_or(ClientError::NoSuchBuffer),
            GroupRef::Channel(_, c) => n
                .channels
                .iter()
                .find(|x| cid(x) == *c)
                .map(|x| &x.group)
                .ok_or(ClientError::NoSuchBuffer),
            GroupRef::Query(_, p) => n
                .queries
                .iter()
                .find(|x| &x.peer == p)
                .map(|x| &x.group)
                .ok_or(ClientError::NoSuchBuffer),
        }
    }

    fn grec_mut(&mut self, g: &GroupRef) -> Result<&mut GroupRec> {
        let n = self.net_mut(g.net())?;
        match g {
            GroupRef::Network(_) => Ok(&mut n.group),
            GroupRef::Devices(_) => n.devices.as_mut().ok_or(ClientError::NoSuchBuffer),
            GroupRef::Channel(_, c) => n
                .channels
                .iter_mut()
                .find(|x| cid(x) == *c)
                .map(|x| &mut x.group)
                .ok_or(ClientError::NoSuchBuffer),
            GroupRef::Query(_, p) => n
                .queries
                .iter_mut()
                .find(|x| &x.peer == p)
                .map(|x| &mut x.group)
                .ok_or(ClientError::NoSuchBuffer),
        }
    }

    fn channel(&self, net: NetworkId, id: &ChannelId) -> Option<&ChannelRec> {
        self.net(net).ok()?.channels.iter().find(|c| cid(c) == *id)
    }

    /// My open channel called `name`, if any (open names are unique in the directory).
    fn open_channel_named(&self, net: NetworkId, name: &str) -> Option<&ChannelRec> {
        self.net(net).ok()?.channels.iter().find(|c| c.name == name && !c.closed)
    }

    /// What every UI shows for a channel: `#name`, or `#name~tag` if closed (SPEC §8.2a).
    /// Depends only on the channel, except that my own closed channels sharing a name and
    /// the shown tag characters both show more of their tags.
    fn channel_display(&self, net: NetworkId, id: &ChannelId) -> Option<String> {
        let n = self.net(net).ok()?;
        let i = n.channels.iter().position(|c| cid(c) == *id)?;
        channel_displays(n).into_iter().nth(i)
    }

    /// Typed `#name` / `#name~tag` → one of my channels (SPEC §8.2a).
    pub fn resolve_channel(&self, net: NetworkId, input: &str) -> Result<BufferId> {
        let input = names::normalize_channel(input);
        let n = self.net(net)?;
        let tags: Vec<Option<String>> = n
            .channels
            .iter()
            .map(|c| c.closed.then(|| chantag::channel_tag(&c.group.group_id.0)))
            .collect();
        let chans: Vec<chantag::Chan> = n
            .channels
            .iter()
            .zip(&tags)
            .map(|(c, t)| chantag::Chan {
                name: &c.name,
                tag: t.as_deref(),
            })
            .collect();
        match chantag::resolve(&input, &chans) {
            chantag::Resolved::One(i) => Ok(BufferId::Channel {
                network: net,
                id: cid(&n.channels[i]),
            }),
            chantag::Resolved::None => Err(ClientError::NoSuchChannel(input)),
            chantag::Resolved::Ambiguous(hits) => {
                let shown = channel_displays(n);
                let list: Vec<&str> = hits.iter().map(|i| shown[*i].as_str()).collect();
                Err(ClientError::AmbiguousChannel(format!(
                    "{input} could be any of {}; type the one you mean",
                    list.join(", ")
                )))
            }
            chantag::Resolved::Invalid(why) => Err(ClientError::Invalid(why)),
        }
    }

    /// The directory entry bound to this MLS group. Listed channels are found by group ID,
    /// never by name: names change (SPEC §8.1a), and a closed channel may share one (§8.2).
    fn dir_entry(&self, net: NetworkId, gid: &[u8]) -> Option<&ChannelAnnouncement> {
        self.net(net).ok()?.directory.iter().find(|d| d.group_id == gid)
    }

    /// Directory metadata of a listed group; defaults if none was ever set.
    fn dir_meta(&self, net: NetworkId, gid: &[u8]) -> ChannelMeta {
        self.net(net)
            .ok()
            .and_then(|n| n.dir_meta.iter().find(|m| m.group_id == gid).cloned())
            .unwrap_or_else(|| ChannelMeta {
                group_id: gid.to_vec(),
                ..Default::default()
            })
    }

    /// The raw server API at `url` (cached per URL).
    pub(crate) fn transport_for(&mut self, url: &str) -> Result<Arc<dyn Transport>> {
        self.last_url = Some(url.to_string());
        if let Some(t) = self.transports.get(url) {
            return Ok(t.clone());
        }
        let t = match &self.cfg.transport_factory {
            Some(f) => f(url),
            None => Arc::new(HttpTransport::new(url)?) as Arc<dyn Transport>,
        };
        self.transports.insert(url.to_string(), t.clone());
        Ok(t)
    }

    /// I/O in a network's scope with its current write key (SPEC §6.3). Inner IDs.
    fn transport_for_net(&mut self, net: NetworkId) -> Result<Link> {
        let n = self.net(net)?;
        let url = n.server_url.clone();
        let scope = Scope::Net {
            net: n
                .server_net
                .ok_or_else(|| ClientError::Invalid("network has no server ID yet".into()))?,
            key: n.write_key.clone(),
        };
        Ok(Link {
            t: self.transport_for(&url)?,
            scope,
        })
    }

    /// Reads by raw ID (invite mailboxes).
    fn raw_link(&mut self, url: &str) -> Result<Link> {
        Ok(Link {
            t: self.transport_for(url)?,
            scope: Scope::Raw,
        })
    }

    /// An invite mailbox, writable with the invite key derived from its secret.
    fn invite_link(&mut self, url: &str, secret: &Secret32) -> Result<Link> {
        Ok(Link {
            t: self.transport_for(url)?,
            scope: Scope::Invite {
                key: kdf::invite_key(secret),
            },
        })
    }

    fn signer_for(&self, sig_pub: &[u8]) -> Result<SignatureKeyPair> {
        SignatureKeyPair::read(self.provider.storage(), sig_pub, SignatureScheme::ED25519)
            .ok_or_else(|| ClientError::Storage("signature key missing".into()))
    }

    fn signer(&self, net: NetworkId) -> Result<SignatureKeyPair> {
        let n = self.net(net)?;
        self.signer_for(&n.sig_pub.0)
    }

    fn cred(&self, net: NetworkId) -> Result<CredentialWithKey> {
        let n = self.net(net)?;
        Ok(CredentialWithKey {
            credential: BasicCredential::new(n.my_member.0.to_vec()).into(),
            signature_key: n.sig_pub.0.clone().into(),
        })
    }

    fn load_group(&self, gid: &[u8]) -> Result<MlsGroup> {
        MlsGroup::load(self.provider.storage(), &GroupId::from_slice(gid))
            .map_err(mls)?
            .ok_or_else(|| ClientError::Mls("group state missing".into()))
    }

    fn load_gref(&self, g: &GroupRef) -> Result<MlsGroup> {
        let gid = self.grec(g)?.group_id.0.clone();
        self.load_group(&gid)
    }

    fn network_members(&self, net: NetworkId) -> Result<Vec<MemberId>> {
        Ok(member_ids(&self.load_gref(&GroupRef::Network(net))?))
    }

    fn my_member(&self, net: NetworkId) -> Result<MemberId> {
        Ok(self.net(net)?.my_member)
    }

    fn display_nick_in(n: &NetworkRec, m: &MemberId) -> String {
        match n.nicks.iter().position(|(x, _)| x == m) {
            None => n
                .former_nicks
                .iter()
                .find(|(x, _)| x == m)
                .map(|(_, k)| k.clone())
                .unwrap_or_else(|| short_hex(m)),
            Some(i) => {
                let nick = &n.nicks[i].1;
                if n.nicks[..i]
                    .iter()
                    .any(|(_, o)| o.eq_ignore_ascii_case(nick))
                {
                    format!("{nick}~{}", &m.to_hex()[..4])
                } else {
                    nick.clone()
                }
            }
        }
    }

    fn display_nick(&self, net: NetworkId, m: &MemberId) -> String {
        match self.net(net) {
            Ok(n) => Self::display_nick_in(n, m),
            Err(_) => short_hex(m),
        }
    }

    /// Resolve a nick (display form, case-insensitive) to a current network member.
    fn member_by_nick(&self, net: NetworkId, nick: &str) -> Result<MemberId> {
        let n = self.net(net)?;
        // One entry per person, not per device (SPEC §3.2).
        let mut members = self.network_members(net)?;
        members.sort();
        members.dedup();
        let hits: Vec<MemberId> = members
            .iter()
            .filter(|m| Self::display_nick_in(n, m).eq_ignore_ascii_case(nick))
            .copied()
            .collect();
        match hits.as_slice() {
            [one] => Ok(*one),
            _ => {
                // Fall back to the raw nick if it is unique.
                let raw: Vec<MemberId> = members
                    .iter()
                    .filter(|m| {
                        n.nicks
                            .iter()
                            .any(|(x, k)| x == *m && k.eq_ignore_ascii_case(nick))
                    })
                    .copied()
                    .collect();
                match raw.as_slice() {
                    [one] => Ok(*one),
                    _ => Err(ClientError::NoSuchNick(nick.to_string())),
                }
            }
        }
    }

    /// Stage a Welcome. `None`: it isn't for a KeyPackage of mine (the inbox is per member,
    /// so my other devices' Welcomes land here too, SPEC §3.2).
    ///
    /// Group state in the store that none of my records points at is a leftover, not a
    /// group I'm in: this device's devices group from before it was removed and linked
    /// again, say. OpenMLS refuses a Welcome to a group it already holds, so a leftover is
    /// deleted before staging; the record-level duplicate check stays with the callers.
    fn stage_welcome(&self, w: Welcome) -> Result<Option<StagedWelcome>> {
        use openmls::prelude::WelcomeError;
        let pw = match ProcessedWelcome::new_from_welcome(&self.provider, &join_config(), w) {
            Ok(pw) => pw,
            Err(WelcomeError::NoMatchingKeyPackage) => return Ok(None),
            Err(e) => return Err(mls(e)),
        };
        let gid = pw.unverified_group_info().group_id().clone();
        let mine = self
            .all_grefs()
            .iter()
            .any(|g| self.grec(g).is_ok_and(|r| r.group_id.0 == gid.as_slice()));
        if !mine && let Ok(Some(mut old)) = MlsGroup::load(self.provider.storage(), &gid) {
            let _ = old.delete(self.provider.storage());
        }
        pw.into_staged_welcome(&self.provider, None).map(Some).map_err(mls)
    }

    fn all_grefs(&self) -> Vec<GroupRef> {
        let mut out = Vec::new();
        for n in &self.state.networks {
            let id: NetworkId = n.id.into();
            out.push(GroupRef::Network(id));
            for c in &n.channels {
                out.push(GroupRef::Channel(id, cid(c)));
            }
            for q in &n.queries {
                out.push(GroupRef::Query(id, q.peer));
            }
            if n.devices.is_some() {
                out.push(GroupRef::Devices(id));
            }
        }
        out
    }

    // ===================================================================================
    // history / lines
    // ===================================================================================

    fn ensure_hist(&mut self, b: &BufferId) {
        if !self.hist.contains_key(b) {
            let lines = self.paths.load_history(b).unwrap_or_else(|e| {
                self.events.push(Event::Error { buffer: None, text: format!("reading history: {e}") });
                vec![]
            });
            let len = lines.len();
            self.hist.insert(
                b.clone(),
                Hist {
                    lines,
                    unread: 0,
                    mentions: 0,
                    for_you: 0,
                    dirty: false,
                },
            );
            // C14: counts come from the persisted read position.
            self.init_read(b, len);
            self.recount(b);
        }
    }

    fn reply_counts(lines: &[StoredLine]) -> HashMap<MsgId, usize> {
        let parent: HashMap<MsgId, Option<MsgId>> = lines
            .iter()
            .filter_map(|l| l.id.map(|id| (id, l.reply_to)))
            .collect();
        let mut counts = HashMap::new();
        for l in lines.iter().filter(|l| !l.state.is_discarded()) {
            let mut cur = l.reply_to;
            let mut depth = 0;
            while let Some(p) = cur {
                *counts.entry(p).or_insert(0) += 1;
                depth += 1;
                if depth > 64 {
                    break;
                }
                cur = parent.get(&p).copied().flatten();
            }
        }
        counts
    }

    fn render(
        &self,
        b: &BufferId,
        seq: usize,
        l: &StoredLine,
        counts: &HashMap<MsgId, usize>,
    ) -> ChatLine {
        let net = b.network();
        let nick_of = |m: &MemberId| match net {
            Some(n) => self.display_nick(n, m),
            None => short_hex(m),
        };
        ChatLine {
            id: l.id,
            buffer: b.clone(),
            from: l.from,
            nick: match (l.kind, &l.from) {
                (Kind::Notice, _) | (_, None) => l.nick.clone(),
                (_, Some(m)) => nick_of(m),
            },
            ts_ms: l.ts_ms,
            kind: match l.kind {
                Kind::Privmsg => LineKind::Privmsg,
                Kind::Action => LineKind::Action,
                Kind::Notice => LineKind::Notice,
            },
            text: l.text.clone(),
            reply_to: l.reply_to,
            reply_count: l.id.and_then(|id| counts.get(&id).copied()).unwrap_or(0),
            edited: l.edited,
            reactions: l
                .reactions
                .iter()
                .filter(|(_, who)| !who.is_empty())
                .map(|(emoji, who)| Reaction {
                    emoji: emoji.clone(),
                    nicks: who.iter().map(nick_of).collect(),
                })
                .collect(),
            mine: l.mine,
            mentions_me: self.mentions_me(b, l),
            seq: seq as u64,
            state: match &l.state {
                StoredState::Sent => crate::api::LineState::Sent,
                StoredState::Pending => crate::api::LineState::Pending,
                StoredState::Failed(r) => crate::api::LineState::Failed(r.clone()),
                StoredState::Discarded => crate::api::LineState::Failed("discarded".into()),
            },
            file: l.file.as_ref().map(|f| crate::api::FileInfo {
                name: f.name.clone(),
                mime: f.mime.clone(),
                size: f.size,
                cached: self.file_is_cached(f),
            }),
            change: l.change.as_ref().map(|c| self.render_change(b, c)),
            // Set by `tag_for_you` where lines leave the engine (it needs the whole buffer).
            for_you: None,
        }
    }

    fn render_id(&mut self, b: &BufferId, id: &MsgId) -> Option<ChatLine> {
        self.ensure_hist(b);
        let h = self.hist.get(b)?;
        let counts = Self::reply_counts(&h.lines);
        let (seq, l) = h.lines.iter().enumerate().find(|(_, l)| l.id.as_ref() == Some(id))?;
        if l.state.is_discarded() {
            return None;
        }
        let mut out = [self.render(b, seq, l, &counts)];
        self.tag_for_you(b, &mut out);
        let [cl] = out;
        Some(cl)
    }

    fn push_line(&mut self, b: &BufferId, line: StoredLine) {
        self.ensure_hist(b);
        if let Some(id) = line.id
            && self.hist[b].lines.iter().rev().take(2000).any(|l| l.id == Some(id))
        {
            return;
        }
        if line.kind != Kind::Notice {
            self.show_query(b);
        }
        let mut line = line;
        let reply_to = line.reply_to;
        let id = line.id;
        if line.mine
            && let Some((t, roster)) = id.and_then(|i| self.sent_pending.remove(&i))
        {
            line.sent_ms = Some(t);
            line.roster = Some(roster);
        }
        // C21: a message line opened just now in the group's current epoch.
        if line.roster.is_none() && line.id.is_some() && line.kind != Kind::Notice {
            line.roster = self.arriving_roster.clone();
        }
        let own_message = line.mine && line.kind != Kind::Notice;
        let idx = {
            let h = self.hist.get_mut(b).unwrap();
            h.lines.push(line);
            h.dirty = true;
            h.lines.len() - 1
        };
        if own_message {
            self.advance_read_over_mine(b, idx);
        }
        // C15: replying follows the thread; so does a reply to my thread or mentioning me.
        let followed = self.auto_follow(b, idx);
        // C14: counts from the read position (unread, mentions, for you).
        self.recount(b);
        let rendered = {
            let h = &self.hist[b];
            let counts = Self::reply_counts(&h.lines);
            let mut out = [self.render(b, h.lines.len() - 1, h.lines.last().unwrap(), &counts)];
            self.tag_for_you(b, &mut out);
            let [cl] = out;
            cl
        };
        self.emit(Event::Line(rendered));
        // Thread ancestors' reply counts changed.
        if id.is_some() {
            let mut cur = reply_to;
            let mut depth = 0;
            while let Some(p) = cur {
                depth += 1;
                if depth > 64 {
                    break;
                }
                match self.render_id(b, &p) {
                    Some(cl) => {
                        cur = cl.reply_to;
                        self.emit(Event::LineUpdated(cl));
                    }
                    None => break,
                }
            }
        }
        if let Some(root) = followed
            && let Ok(s) = self.thread_summary(b, root)
        {
            self.emit(Event::ThreadUpdated(s));
        }
    }

    /// Show a query closed on this device again (a new message in it, or `/query`).
    /// Anything else, or a query that's open, is left alone.
    fn show_query(&mut self, b: &BufferId) {
        let BufferId::Query { network, peer } = b else { return };
        let Ok(n) = self.net_mut(*network) else { return };
        let Some(q) = n.queries.iter_mut().find(|q| q.peer == *peer && q.hidden) else {
            return;
        };
        q.hidden = false;
        self.dirty = true;
        if let Some(bi) = self.buffer_info(b) {
            self.emit(Event::BufferOpened(bi));
        }
    }

    fn notice(&mut self, b: &BufferId, marker: &str, text: String) {
        self.push_line(
            b,
            StoredLine {
                id: None,
                from: None,
                nick: marker.to_string(),
                ts_ms: now_ms(),
                kind: Kind::Notice,
                text,
                reply_to: None,
                edited: false,
                reactions: vec![],
                mine: true, // notices never count as unread
                state: StoredState::Sent,
                file: None,
                change: None,
                sent_ms: None,
                roster: None,
            },
        );
    }

    fn where_name(&self, g: &GroupRef) -> String {
        match g {
            GroupRef::Network(n) => self
                .net(*n)
                .map(|x| x.name.clone())
                .unwrap_or_else(|_| "the network".into()),
            GroupRef::Channel(n, c) => self
                .channel_display(*n, c)
                .unwrap_or_else(|| "the channel".into()),
            GroupRef::Query(n, p) => format!("query with {}", self.display_nick(*n, p)),
            GroupRef::Devices(_) => "your devices".into(),
        }
    }

    /// Display nick of every member with a known nick (collision suffixes included).
    fn nick_map(&self, net: NetworkId) -> HashMap<MemberId, String> {
        match self.net(net) {
            Ok(n) => n
                .nicks
                .iter()
                .map(|(m, _)| (*m, Self::display_nick_in(n, m)))
                .collect(),
            Err(_) => HashMap::new(),
        }
    }

    /// After nicks changed, re-send recent lines whose sender or reactors now display
    /// differently. Lines are rendered with the nick known at the time, so a line that
    /// arrived before its sender's Nick showed a raw member ID until reload.
    fn refresh_nicks(&mut self, net: NetworkId, before: &HashMap<MemberId, String>) {
        const RECENT: usize = 500;
        let after = self.nick_map(net);
        let changed: std::collections::HashSet<MemberId> = after
            .iter()
            .filter(|(m, d)| before.get(m) != Some(d))
            .map(|(m, _)| *m)
            .collect();
        if changed.is_empty() {
            return;
        }
        let touches = |l: &StoredLine| {
            l.id.is_some()
                && (l.from.is_some_and(|f| changed.contains(&f))
                    || l.reactions.iter().any(|(_, who)| who.iter().any(|w| changed.contains(w))))
        };
        let mut out = Vec::new();
        for (b, h) in &self.hist {
            if b.network() != Some(net) {
                continue;
            }
            let start = h.lines.len().saturating_sub(RECENT);
            if !h.lines[start..].iter().any(touches) {
                continue;
            }
            let counts = Self::reply_counts(&h.lines);
            let from = out.len();
            for (seq, l) in h.lines.iter().enumerate().skip(start) {
                if touches(l) {
                    out.push(self.render(b, seq, l, &counts));
                }
            }
            self.tag_for_you(b, &mut out[from..]);
        }
        for cl in out {
            self.emit(Event::LineUpdated(cl));
        }
    }

    fn members_changed_all(&mut self, net: NetworkId) {
        let Ok(n) = self.net(net) else { return };
        let mut bufs = vec![BufferId::Network(net)];
        for c in &n.channels {
            bufs.push(BufferId::Channel {
                network: net,
                id: cid(c),
            });
        }
        for q in &n.queries {
            bufs.push(BufferId::Query {
                network: net,
                peer: q.peer,
            });
        }
        for b in bufs {
            if matches!(b, BufferId::Query { .. })
                && let Some(info) = self.buffer_info(&b)
            {
                // The peer's nick (the query's title) may have changed.
                self.emit(Event::BufferUpdated(info));
            }
            self.emit(Event::MembersChanged(b));
        }
        if let Ok(info) = self.network_info(net) {
            self.emit(Event::NetworkUpdated(info));
        }
    }

    // ===================================================================================
    // MLS plumbing: groups, sending, committing, syncing
    // ===================================================================================

    fn new_group_with(
        &self,
        signer: &SignatureKeyPair,
        cred: CredentialWithKey,
        label: Option<&GroupLabel>,
    ) -> Result<GroupRec> {
        let gid = MemberId::random().0.to_vec();
        let group = MlsGroup::new_with_group_id(
            &self.provider,
            signer,
            &create_config(label)?,
            GroupId::from_slice(&gid),
            cred,
        )
        .map_err(mls)?;
        let keys = epoch_secret(&group, &self.provider)?;
        Ok(GroupRec {
            group_id: B64(gid),
            cur: MailboxCursor::for_epoch(keys),
            prev: None,
            prev_until_ms: 0,
            legacy: None,
            wake: Default::default(),
        })
    }

    fn new_group(&self, net: NetworkId, label: &GroupLabel) -> Result<GroupRec> {
        let signer = self.signer(net)?;
        let cred = self.cred(net)?;
        self.new_group_with(&signer, cred, Some(label))
    }

    /// Encrypt + append an application message. Does not echo locally.
    async fn send_app(&mut self, g: &GroupRef, body: AppBody) -> Result<(MsgId, AppMessage)> {
        let msg = AppMessage::new(body);
        let id = self.send_msg(g, &msg).await?;
        Ok((id, msg))
    }

    /// SPEC §8.4: build a commit, check it against our own policy (a commit honest peers
    /// reject would fork us off), append it to the epoch mailbox, and merge it unless an
    /// earlier *valid* commit is already there. Returns `None` if `build` decided there was
    /// nothing to do, else the Welcome (if any).
    async fn commit_with<F>(
        &mut self,
        g: &GroupRef,
        mut build: F,
    ) -> Result<Option<Option<MlsMessageOut>>>
    where
        F: FnMut(
                &mut MlsGroup,
                &RProvider,
                &SignatureKeyPair,
            ) -> Result<Option<(MlsMessageOut, Option<MlsMessageOut>)>>
            + Send,
    {
        let net = g.net();
        let t = self.transport_for_net(net)?;
        let signer = self.signer(net)?;
        for attempt in 0..COMMIT_ATTEMPTS {
            self.sync_group(g).await?;
            let rec = self.grec(g)?.clone();
            let mut group = self.load_group(&rec.group_id.0)?;
            // The guards on Welcomes, GroupInfos, KeyPackages and commits protect new
            // input; a tree this client merged before they existed (0.2.24) may still hold
            // a key of the wrong length, and `build` encrypts a path to every copath node
            // before `check_staged` sees the result. So the *saved* tree is checked here,
            // before every commit (treecheck; a length check per node, cheap next to the
            // commit itself).
            if !treecheck::tree_ok(&group.export_ratchet_tree()) {
                return Err(ClientError::NotPermitted(
                    "this group's saved state holds an encryption key of the wrong length \
                     (from a member accepted before the key-length guard), so no membership \
                     change or rekey can be made in it: leave and rejoin"
                        .into(),
                ));
            }
            let before = member_ids(&group);
            let before_leaves = leaves(&group);
            let Some((commit, welcome)) = build(&mut group, &self.provider, &signer)? else {
                return Ok(None);
            };
            let mut new_gen = false;
            if let Some(sc) = group.pending_commit() {
                let own = Sender::Member(group.own_leaf_index());
                if let Err(e) = self.check_staged(g, &group, sc, &own) {
                    group
                        .clear_pending_commit(self.provider.storage())
                        .map_err(mls)?;
                    return Err(e);
                }
                new_gen = matches!(g, GroupRef::Network(_)) && starts_generation(&group, sc, &own);
            }
            let sealed =
                seal::seal(&rec.cur.seal, &rec.cur.mailbox, &Payload::Mls(to_bytes(&commit)?))?;
            match t.append_epoch(&rec.cur, sealed).await? {
                AppendOutcome::Appended { seq } => {
                    if seq > rec.cur.cursor + 1 {
                        // Entries landed since the sync, and the server doesn't say which
                        // are commits: the first valid commit wins (SPEC §8.4), so read
                        // them. Our pending commit stays in storage while we look.
                        drop(group);
                        if self.process_before(g, seq).await? {
                            tokio::time::sleep(Duration::from_millis(20 * (1 << attempt))).await;
                            continue;
                        }
                        group = self.load_group(&rec.group_id.0)?;
                    }
                    let me = self.my_member(net)?;
                    let kicks = group
                        .pending_commit()
                        .map(|sc| removals_by_others(&group, sc, &Sender::Member(group.own_leaf_index())))
                        .unwrap_or_default();
                    group.merge_pending_commit(&self.provider).map_err(mls)?;
                    if new_gen {
                        self.rotate_local(net, &group)?;
                    }
                    if matches!(g, GroupRef::Network(_)) {
                        self.prune_ops(net, &group);
                    }
                    let after = member_ids(&group);
                    let keys = epoch_secret(&group, &self.provider)?;
                    {
                        let gr = self.grec_mut(g)?;
                        let mut old = gr.cur.clone();
                        old.my_seqs.insert(seq);
                        gr.prev = Some(old);
                        gr.prev_until_ms = now_ms() + PREV_WINDOW_MS;
                        gr.cur = MailboxCursor::for_epoch(keys);
                    }
                    self.dirty = true;
                    self.membership_notices(g, &before, &after, Some(me), &kicks);
                    self.device_notices(g, &before_leaves, &leaves(&group));
                    if matches!(g, GroupRef::Network(_)) {
                        self.note_departures(net, &before, &group);
                        self.settle_recovery(net, &leaves(&group));
                    }
                    self.kick_reasons.clear();
                    if let GroupRef::Channel(..) = g {
                        if let Err(e) = self.publish_join_info(g).await {
                            self.report(Some(g.buffer()), &e);
                        }
                        // Webhooks follow the epoch (SPEC §8.12); a removed leaf held the
                        // delegated key, so it is rotated too, and an added one is told.
                        let now_leaves = leaves(&group);
                        let removed = before_leaves.iter().any(|l| !now_leaves.contains(l));
                        let added = now_leaves.iter().any(|l| !before_leaves.contains(l));
                        let epoch = self.grec(g)?.cur.epoch.clone();
                        if let Some(epoch) = epoch {
                            self.hooks_after_commit(g, &epoch, removed, added).await;
                        }
                    }
                    if new_gen {
                        // Committer first: register the new key right away (SPEC §7.4).
                        if let Err(e) = self.register_key(net).await {
                            self.report(Some(g.buffer()), &e);
                        }
                    }
                    return Ok(Some(welcome));
                }
                AppendOutcome::CommitConflict { .. } => {
                    // Only join-signed appends are capped (SPEC §6.2), so a member never gets here;
                    // if a server says so anyway, back off and retry.
                    group
                        .clear_pending_commit(self.provider.storage())
                        .map_err(mls)?;
                    tokio::time::sleep(Duration::from_millis(20 * (1 << attempt))).await;
                }
            }
        }
        Err(ClientError::Mls(format!(
            "commit to {} failed after {COMMIT_ATTEMPTS} attempts (contention)",
            self.where_name(g)
        )))
    }

    /// Process the current mailbox's entries with seq < `stop` (the seq our own commit got).
    /// Returns true if one of them was a valid commit: it won and the group advanced.
    async fn process_before(&mut self, g: &GroupRef, stop: u64) -> Result<bool> {
        let t = self.transport_for_net(g.net())?;
        let mut cur = self.grec(g)?.cur.clone();
        'pages: for _ in 0..MAX_PAGES {
            let page = t.fetch(&cur.mailbox, cur.cursor, FETCH_LIMIT).await?;
            if !matches!(g, GroupRef::Network(_)) && page.entries.iter().any(|e| is_commit(&cur, e)) {
                self.network_seen_after(g.net(), now_ms()).await?;
                if self.grec(g).is_err() {
                    return Ok(true);
                }
            }
            let more = page.more && !page.entries.is_empty();
            for e in page.entries {
                if e.seq >= stop {
                    break 'pages;
                }
                let mine = cur.my_seqs.contains(&e.seq);
                cur.advance(e.seq);
                self.dirty = true;
                if mine {
                    continue;
                }
                let hook_entry = rainshadow_proto::hook::is_hook_envelope(&e.sealed);
                match self.process_entry(g, &cur, &e)? {
                    Outcome::Normal => {}
                    Outcome::Invalid(why) => {
                        self.ignored(g, &why);
                        if !hook_entry {
                            self.note_rejected(g, &cur.mailbox);
                        }
                    }
                    Outcome::Removed => return Ok(true),
                    Outcome::Advanced(keys) => {
                        let gr = self.grec_mut(g)?;
                        gr.prev = Some(cur);
                        gr.prev_until_ms = now_ms() + PREV_WINDOW_MS;
                        gr.cur = MailboxCursor::for_epoch(keys);
                        return Ok(true);
                    }
                }
            }
            if !more {
                break;
            }
        }
        self.grec_mut(g)?.cur = cur;
        Ok(false)
    }

    fn ignored(&self, g: &GroupRef, why: &str) {
        tracing::warn!(target: "rainshadow", "ignored an entry in {}: {why}", self.where_name(g));
    }

    /// Fetch and process everything new in a group's mailboxes. Channels and queries first
    /// refresh their network, whose leaves are the identity binding every check uses.
    async fn sync_group(&mut self, g: &GroupRef) -> Result<()> {
        let net = g.net();
        if !matches!(g, GroupRef::Network(_)) {
            let fresh = self
                .net_synced
                .get(&net)
                .is_some_and(|t| now_ms().saturating_sub(*t) < NET_FRESH_MS);
            if !fresh {
                self.sync_mailboxes(&GroupRef::Network(net)).await?;
                // The refresh may have dropped this group (e.g. I'm off the network now).
                if self.grec(g).is_err() {
                    return Ok(());
                }
            }
        }
        self.sync_mailboxes(g).await
    }

    async fn sync_mailboxes(&mut self, g: &GroupRef) -> Result<()> {
        let net = g.net();
        if let GroupRef::Network(_) = g {
            self.net_synced.insert(net, now_ms());
            if self.net(net)?.network_secret.is_none() {
                self.prescan_snapshot(net).await?;
                if self.net(net)?.network_secret.is_none() {
                    // Can't judge commits without the inviter's snapshot (ops); wait.
                    return Ok(());
                }
            }
        }
        let t = self.transport_for_net(net)?;
        if !self.drain_legacy(g, &t).await? {
            return Ok(());
        }
        let is_net = matches!(g, GroupRef::Network(_));
        let mut seen_from = u64::MAX;
        loop {
            let mut cur = self.grec(g)?.cur.clone();
            let mut outcome = Outcome::Normal;
            'pages: for _ in 0..MAX_PAGES {
                let (page, lo, hi) = self.fetch_page(&t, &cur.mailbox, cur.cursor).await?;
                if is_net {
                    seen_from = lo;
                } else if page.entries.iter().any(|e| is_commit(&cur, e)) {
                    // SPEC §8.5: judge channel commits against a network log read after
                    // this page was fetched.
                    self.network_seen_after(net, hi).await?;
                    if self.grec(g).is_err() {
                        return Ok(());
                    }
                }
                let more = page.more && !page.entries.is_empty();
                for e in page.entries {
                    let mine = cur.my_seqs.contains(&e.seq);
                    cur.advance(e.seq);
                    self.dirty = true;
                    if mine {
                        continue;
                    }
                    // A rejected hook entry isn't a member's junk: anyone with the hook
                    // token could post those, so they never count toward the join cap.
                    let hook_entry = rainshadow_proto::hook::is_hook_envelope(&e.sealed);
                    match self.process_entry(g, &cur, &e)? {
                        Outcome::Normal => {}
                        Outcome::Invalid(why) => {
                            self.ignored(g, &why);
                            if !hook_entry {
                                self.note_rejected(g, &cur.mailbox);
                            }
                        }
                        o => {
                            outcome = o;
                            break 'pages;
                        }
                    }
                }
                if !more {
                    break;
                }
            }
            match outcome {
                Outcome::Removed => return Ok(()),
                Outcome::Advanced(keys) => {
                    let gr = self.grec_mut(g)?;
                    gr.prev = Some(cur);
                    gr.prev_until_ms = now_ms() + PREV_WINDOW_MS;
                    gr.cur = MailboxCursor::for_epoch(keys);
                    continue;
                }
                _ => {
                    self.grec_mut(g)?.cur = cur;
                    break;
                }
            }
        }
        if is_net && seen_from != u64::MAX {
            self.net_seen.insert(net, seen_from);
        }
        // Late application messages in the previous epoch's mailbox.
        let rec = self.grec(g)?.clone();
        if let Some(mut prev) = rec.prev {
            if now_ms() > rec.prev_until_ms {
                self.grec_mut(g)?.prev = None;
                self.dirty = true;
                return Ok(());
            }
            for _ in 0..MAX_PAGES {
                let (page, _, _) = self.fetch_page(&t, &prev.mailbox, prev.cursor).await?;
                let more = page.more && !page.entries.is_empty();
                for e in page.entries {
                    let mine = prev.my_seqs.contains(&e.seq);
                    prev.advance(e.seq);
                    self.dirty = true;
                    if mine || is_commit(&prev, &e) {
                        continue;
                    }
                    match self.process_entry(g, &prev, &e)? {
                        Outcome::Removed => return Ok(()),
                        Outcome::Invalid(why) => self.ignored(g, &why),
                        _ => {}
                    }
                }
                if !more {
                    break;
                }
            }
            if let Ok(gr) = self.grec_mut(g) {
                gr.prev = Some(prev);
            }
        }
        Ok(())
    }

    /// A joiner can't judge network commits before it has the inviter's `StateSnapshot`
    /// (ops, directory). Process the current epoch's non-commit entries first, in log
    /// order, and remember their seqs so the main pass skips them (SPEC §7.2). Everything in
    /// one epoch mailbox is encrypted under that epoch, so taking app messages ahead of a
    /// commit (to the next epoch) doesn't affect decryption.
    async fn prescan_snapshot(&mut self, net: NetworkId) -> Result<()> {
        let g = GroupRef::Network(net);
        let t = self.transport_for_net(net)?;
        // A join that was under way when this client upgraded: the snapshot may be in the
        // epoch's legacy mailbox (SPEC §6.7).
        for legacy in [true, false] {
            let rec = self.grec(&g)?;
            let Some(mut cur) = (if legacy { rec.legacy.clone() } else { Some(rec.cur.clone()) }) else {
                continue;
            };
            let mut after = cur.cursor;
            for _ in 0..MAX_PAGES {
                let page = t.fetch(&cur.mailbox, after, FETCH_LIMIT).await?;
                let more = page.more && !page.entries.is_empty();
                for e in page.entries {
                    after = e.seq;
                    if cur.my_seqs.contains(&e.seq) || is_commit(&cur, &e) {
                        continue;
                    }
                    cur.my_seqs.insert(e.seq);
                    if let Outcome::Invalid(why) = self.process_entry(&g, &cur, &e)? {
                        self.ignored(&g, &why);
                    }
                }
                if !more {
                    break;
                }
            }
            let gr = self.grec_mut(&g)?;
            match (legacy, gr.legacy.as_mut()) {
                (true, Some(l)) => l.my_seqs = cur.my_seqs,
                (true, None) => {}
                (false, _) => gr.cur.my_seqs = cur.my_seqs,
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// State saved by a release before signed epoch mailboxes names the current epoch's
    /// mailbox the old way (SPEC §6.7). Read that mailbox to its end, commits included, as
    /// the first part of the epoch, then forget it: nothing can append there any more. If it
    /// holds a commit, the group advances, and what members who upgraded first posted in the
    /// epoch's new mailbox is read as the previous epoch's late messages. Returns false if
    /// the group is gone.
    async fn drain_legacy(&mut self, g: &GroupRef, t: &Link) -> Result<bool> {
        let Some(mut leg) = self.grec(g)?.legacy.clone() else {
            return Ok(true);
        };
        let mut outcome = Outcome::Normal;
        let mut done = false;
        'pages: for _ in 0..MAX_PAGES {
            let (page, _, hi) = self.fetch_page(t, &leg.mailbox, leg.cursor).await?;
            if !matches!(g, GroupRef::Network(_)) && page.entries.iter().any(|e| is_commit(&leg, e)) {
                self.network_seen_after(g.net(), hi).await?;
                if self.grec(g).is_err() {
                    return Ok(false);
                }
            }
            let more = page.more && !page.entries.is_empty();
            for e in page.entries {
                let mine = leg.my_seqs.contains(&e.seq);
                leg.advance(e.seq);
                self.dirty = true;
                if mine {
                    continue;
                }
                match self.process_entry(g, &leg, &e)? {
                    Outcome::Normal => {}
                    Outcome::Invalid(why) => self.ignored(g, &why),
                    o => {
                        outcome = o;
                        break 'pages;
                    }
                }
            }
            if !more {
                done = true;
                break;
            }
        }
        match outcome {
            Outcome::Removed => return Ok(false),
            Outcome::Advanced(secret) => {
                let gr = self.grec_mut(g)?;
                let same = std::mem::replace(&mut gr.cur, MailboxCursor::for_epoch(secret));
                gr.prev = Some(same);
                gr.prev_until_ms = now_ms() + PREV_WINDOW_MS;
                gr.legacy = None;
            }
            _ => self.grec_mut(g)?.legacy = (!done).then_some(leg),
        }
        self.dirty = true;
        Ok(true)
    }

    /// Identity binding of a network: member ID → signature key of its current leaves.
    fn binding(&self, net: NetworkId) -> Result<Binding> {
        Ok(policy::binding_from(&leaves(
            &self.load_gref(&GroupRef::Network(net))?,
        )))
    }

    /// If an invite's inviter fingerprint belongs to a member of a network we're already on,
    /// return (network name, inviter's nick). Lets us refuse a duplicate join locally; the
    /// link deliberately carries no network ID.
    fn network_with_inviter(&self, fp: &Fingerprint) -> Option<(String, String)> {
        // A join whose snapshot never came (the inviter went away between the commit and
        // the snapshot) isn't "on" the network: it must not block a fresh invite.
        self.state.networks.iter().filter(|n| n.network_secret.is_some()).find_map(|n| {
            let net: NetworkId = n.id.into();
            let b = self.binding(net).ok()?;
            let (m, _) = b.iter().find(|(_, ks)| ks.iter().any(|k| kdf::fingerprint(k) == *fp))?;
            Some((n.name.clone(), Self::display_nick_in(n, m)))
        })
    }

    fn leaf_bound(&self, net: NetworkId, l: &LeafId) -> Bound {
        match self.binding(net) {
            Ok(b) => policy::bound(&b, l),
            Err(_) => Bound::Unknown,
        }
    }

    fn require_bound(&self, net: NetworkId, l: &LeafId, what: &str) -> Result<()> {
        match self.leaf_bound(net, l) {
            Bound::Yes => Ok(()),
            Bound::WrongKey => Err(ClientError::NotPermitted(format!(
                "{what} uses a key that doesn't belong to that network member"
            ))),
            Bound::Unknown => Err(ClientError::NotPermitted(format!(
                "{what} is not a network member"
            ))),
        }
    }

    /// A group just joined from a Welcome is kept only if every key in its ratchet tree is
    /// one we can encrypt to (treecheck; the leaves were checked on the staged Welcome, this
    /// covers the parent nodes). Otherwise its state is deleted again.
    fn keep_if_tree_ok(&self, mut group: MlsGroup) -> Result<MlsGroup> {
        if treecheck::tree_ok(&group.export_ratchet_tree()) {
            return Ok(group);
        }
        let _ = group.delete(self.provider.storage());
        Err(ClientError::NotPermitted(
            "ignored a Welcome to a group with an encryption key of the wrong length".into(),
        ))
    }

    /// Op status goes with network membership (SPEC §7.4, §8.4a): after a network commit,
    /// drop ops that are no longer in the group, so a kicked op (or one acting from a
    /// removed device) has no rights left in any channel before the cascade reaches it.
    fn prune_ops(&mut self, net: NetworkId, group: &MlsGroup) {
        let members = member_ids(group);
        if let Ok(n) = self.net_mut(net) {
            let before = n.ops.len();
            n.ops.retain(|m| members.contains(m));
            if n.ops.len() != before {
                self.dirty = true;
            }
        }
    }

    /// Check a staged commit (received, or our own before sending) against SPEC §8.4a.
    fn check_staged(
        &self,
        g: &GroupRef,
        before: &MlsGroup,
        sc: &StagedCommit,
        sender: &Sender,
    ) -> Result<()> {
        let s = summarize(before, sc, sender)?;
        // Every key the tree would hold after this commit must be one we can encrypt to
        // (treecheck): a truncated one would make every later path commit panic.
        let tree = sc
            .export_ratchet_tree(self.provider.crypto(), before.export_ratchet_tree())
            .map_err(|e| ClientError::Mls(format!("{e:?}")))?;
        if tree.is_some_and(|t| !treecheck::tree_ok(&t)) {
            return Err(ClientError::NotPermitted(
                "commit carries an encryption key of the wrong length".into(),
            ));
        }
        let n = self.net(g.net())?;
        let (kind, binding) = match g {
            GroupRef::Network(_) => (policy::Kind::Network, None),
            GroupRef::Channel(..) => (policy::Kind::Channel, Some(self.binding(g.net())?)),
            GroupRef::Query(..) => (policy::Kind::Query, Some(self.binding(g.net())?)),
            GroupRef::Devices(..) => (policy::Kind::Devices, Some(self.binding(g.net())?)),
        };
        // Only an open channel has a creator: the one its directory entry (for this very
        // group, under its own name) names. Closed channels aren't in the directory, so
        // nobody can claim to have created one by announcing its group ID.
        let channel_creator = match g {
            GroupRef::Channel(net, c) => self
                .channel(*net, c)
                .filter(|c| !c.closed)
                .and_then(|_| self.dir_entry(*net, before.group_id().as_slice()))
                .map(|d| d.created_by)
                // Kick rights go with network membership (SPEC §7.4): a kicked creator
                // keeps none, even before the cascade has reached this channel.
                .filter(|c| binding.as_ref().is_some_and(|b| b.contains_key(c))),
            _ => None,
        };
        let gated = Self::gated_members(n);
        let ctx = policy::Ctx {
            kind,
            ops: &n.ops,
            channel_creator,
            binding: binding.as_ref(),
            former_members: &n.former_members,
            recovery: policy::Recovery {
                gated: &gated,
                auths: &n.recovery_auths,
            },
        };
        policy::check_commit(&ctx, &s).map_err(|r| ClientError::NotPermitted(r.0))?;
        // The lock is for listed channels (SPEC §8.1a). Secret ones have no join slot to
        // protect, and locking one would only keep older clients from being invited.
        if s.props.iter().any(|p| matches!(p, Prop::InviteOnly(_)))
            && !matches!(g, GroupRef::Channel(net, c) if self.channel(*net, c).is_some_and(|c| !c.closed))
        {
            return Err(ClientError::NotPermitted(
                "only listed channels can be locked invite-only".into(),
            ));
        }
        // SPEC §7.2: a leaf from a client that predates devices would fork off a network
        // where members have several.
        if self.require_device_capable()
            && matches!(g, GroupRef::Network(_))
            && sc
                .add_proposals()
                .any(|p| !device_capable(p.add_proposal().key_package().leaf_node()))
        {
            return Err(ClientError::NotPermitted(
                "added leaf comes from a client that predates several devices per member".into(),
            ));
        }
        Ok(())
    }

    /// After a network commit: members whose last leaf it removed are former members
    /// (SPEC §7.3): their IDs can't be added again (§8.4a), and their nick claims go, so a
    /// later claimant of the same nick gets it plain. Called after the membership notices,
    /// which still name the leaver by nick.
    fn note_departures(&mut self, net: NetworkId, before: &[MemberId], group: &MlsGroup) {
        let after = member_ids(group);
        let gone: Vec<MemberId> = before.iter().filter(|m| !after.contains(m)).copied().collect();
        if gone.is_empty() {
            return;
        }
        let nicks_before = self.nick_map(net);
        let Ok(n) = self.net_mut(net) else { return };
        for m in &gone {
            if !n.former_members.contains(m) {
                n.former_members.push(*m);
            }
            let shown = Self::display_nick_in(n, m);
            n.former_nicks.retain(|(x, _)| x != m);
            n.former_nicks.push((*m, shown));
        }
        n.nicks.retain(|(m, _)| !gone.contains(m));
        self.dirty = true;
        self.refresh_nicks(net, &nicks_before);
    }

    /// Right after `StateSnapshot` and `ChannelMetaSnapshot`, to a member I just added: who
    /// has left (SPEC §7.3). Sent even when empty, so the joiner stops expecting one.
    async fn send_former_members(&mut self, net: NetworkId) -> Result<()> {
        let former = self.net(net)?.former_members.clone();
        self.send_app(&GroupRef::Network(net), AppBody::FormerMembersSnapshot(former))
            .await?;
        Ok(())
    }

    fn process_entry(
        &mut self,
        g: &GroupRef,
        mb: &MailboxCursor,
        e: &FetchedEntry,
    ) -> Result<Outcome> {
        // A webhook entry (SPEC §8.12): sealed by a sealer to the epoch's hook key, not by a
        // member to the seal key. Its version byte says so.
        if rainshadow_proto::hook::is_hook_envelope(&e.sealed) {
            return Ok(self.process_hook_entry(g, mb, e));
        }
        let payload = match seal::open(&mb.seal, &mb.mailbox, &e.sealed) {
            Ok(p) => p,
            Err(err) => return Ok(Outcome::Invalid(format!("seal: {err}"))),
        };
        let Payload::Mls(bytes) = payload else {
            return Ok(Outcome::Invalid("not an MLS message".into()));
        };
        let pm = match parse_msg(&bytes).and_then(|m| m.try_into_protocol_message().map_err(mls)) {
            Ok(pm) => pm,
            Err(err) => return Ok(Outcome::Invalid(err.to_string())),
        };
        let gid = self.grec(g)?.group_id.0.clone();
        let mut group = self.load_group(&gid)?;
        let before = member_ids(&group);
        let before_leaves = leaves(&group);
        let processed = match group.process_message(&self.provider, pm) {
            Ok(p) => p,
            Err(err) => return Ok(Outcome::Invalid(format!("{err:?}"))),
        };
        let sender = processed.sender().clone();
        let at_current = processed.epoch() == group.epoch();
        // The leaf at the sender's index *now*, which is only the signer if the index still
        // holds the same member: an application message from a past epoch
        // (`max_past_epochs`) was verified by OpenMLS against the leaf of that epoch, and the
        // index may since have been blanked and given to someone else. A message whose
        // signer isn't the leaf's current member is dropped, never attributed to them.
        let signer = member_id_of(processed.credential());
        let sender_leaf = match &sender {
            Sender::Member(i) => leaf_at(&group, *i).filter(|l| signer == Some(l.member)),
            _ => None,
        };
        match processed.into_content() {
            ProcessedMessageContent::ApplicationMessage(am) => {
                let Some(s) = sender_leaf else {
                    return Ok(Outcome::Invalid("application message from a non-member".into()));
                };
                if !matches!(g, GroupRef::Network(_)) && self.leaf_bound(g.net(), &s) != Bound::Yes
                {
                    return Ok(Outcome::Invalid(
                        "sender is not the network member it claims to be".into(),
                    ));
                }
                let bytes = am.into_bytes();
                // C21: sealed in the epoch the group is in, so its members are the ones it
                // was sealed for. From a past epoch they aren't known here: left unrecorded.
                self.arriving_roster = at_current.then(|| self.keep_roster(member_ids(&group)));
                self.apply_app(g, &s, &gid, &bytes);
                self.arriving_roster = None;
                Ok(Outcome::Normal)
            }
            ProcessedMessageContent::ProposalMessage(qp) => {
                let ok = match &sender_leaf {
                    Some(s) => prop_of(&group, qp.proposal(), Some(s.clone()))
                        .map(|p| policy::proposal_ok(&p, s))
                        .unwrap_or(false),
                    None => false,
                };
                if !ok {
                    return Ok(Outcome::Invalid(
                        "ignored a proposal other than a self-remove".into(),
                    ));
                }
                group
                    .store_pending_proposal(self.provider.storage(), *qp)
                    .map_err(mls)?;
                self.dirty = true;
                Ok(Outcome::Normal)
            }
            ProcessedMessageContent::StagedCommitMessage(sc) => {
                if let Err(why) = self.check_staged(g, &group, &sc, &sender) {
                    return Ok(Outcome::Invalid(format!("rejected commit: {why}")));
                }
                let kicks = removals_by_others(&group, &sc, &sender);
                // C16: who made the change, as the verified commit states it. An external
                // commit is the joiner's own.
                let actor = match &sender {
                    Sender::Member(_) => sender_leaf.as_ref().map(|l| l.member),
                    _ => None,
                };
                let removed = sc.self_removed();
                let new_gen =
                    matches!(g, GroupRef::Network(_)) && starts_generation(&group, &sc, &sender);
                let net = g.net();
                let me = self.my_member(net).ok();
                // SPEC §3.3: a recovery permission for my own identity was in the log, so
                // a commit that drops this leaf is the owner taking the identity back.
                let recovered_me = matches!(g, GroupRef::Network(_))
                    && me.is_some_and(|m| {
                        self.net(net).is_ok_and(|n| {
                            n.recovery_auths
                                .iter()
                                .any(|a| a.member == m && matches!(a.action, RecoveryAction::Rejoin { .. }))
                        })
                    });
                group.merge_staged_commit(&self.provider, *sc).map_err(mls)?;
                self.dirty = true;
                if removed || !group.is_active() {
                    let by = kicks.iter().find(|(r, _)| Some(*r) == me).map(|(_, by)| *by);
                    let why = match by {
                        _ if recovered_me => {
                            "this device was removed: the identity was recovered with its recovery key on another device"
                                .to_string()
                        }
                        // My other device removed this one (SPEC §3.2).
                        Some(by) if Some(by) == me => "this device was removed by your other device".to_string(),
                        Some(by) => format!("you were removed by {}", self.display_nick(net, &by)),
                        None => "you were removed".to_string(),
                    };
                    self.drop_group_local_by(g, &why, by)?;
                    return Ok(Outcome::Removed);
                }
                if new_gen {
                    self.rotate_local(net, &group)?;
                }
                if matches!(g, GroupRef::Network(_)) {
                    self.prune_ops(net, &group);
                }
                // Removals by someone else are stated by the verified commit (the commit's
                // signer is the remover), never by forgeable chat text: membership_notices.
                let after = member_ids(&group);
                self.membership_notices(g, &before, &after, actor, &kicks);
                self.device_notices(g, &before_leaves, &leaves(&group));
                if matches!(g, GroupRef::Network(_)) {
                    self.note_departures(net, &before, &group);
                    self.settle_recovery(net, &leaves(&group));
                }
                let secret = epoch_secret(&group, &self.provider)?;
                if let GroupRef::Channel(..) = g {
                    // Webhooks follow the epoch (SPEC §8.12): a removed leaf held the
                    // delegated key, a newcomer doesn't have the hooks yet.
                    let now_leaves = leaves(&group);
                    let removed = before_leaves.iter().any(|l| !now_leaves.contains(l));
                    let added = now_leaves.iter().any(|l| !before_leaves.contains(l));
                    self.hooks_epoch_advanced(g, &group, &secret, removed, added);
                }
                Ok(Outcome::Advanced(secret))
            }
            _ => Ok(Outcome::Normal),
        }
    }

    /// C16: seams for a merged commit. `actor` made it (None: an external join, or
    /// unknown); `kicks` are its removals by someone other than the removed member.
    fn membership_notices(
        &mut self,
        g: &GroupRef,
        before: &[MemberId],
        after: &[MemberId],
        actor: Option<MemberId>,
        kicks: &[(MemberId, MemberId)],
    ) {
        // By member: a member's other devices come and go without a seam (SPEC §3.2).
        let mut joined: Vec<MemberId> = after.iter().filter(|m| !before.contains(m)).copied().collect();
        let mut left: Vec<MemberId> = before.iter().filter(|m| !after.contains(m)).copied().collect();
        joined.dedup();
        left.dedup();
        if joined.is_empty() && left.is_empty() {
            return;
        }
        // SPEC §8.9: ex-members hold my old cap and joiners never saw it.
        self.mark_wake_dirty(g);
        self.clear_activity_of_leavers(g, &left);
        let net = g.net();
        if let GroupRef::Network(_) = g {
            // A new member that never sends its `Nick` is a leaf from an unfinished join
            // (SPEC §7.4); ops remove it after a deadline.
            self.note_silent_joiners(net, &joined);
        }
        let me = self.my_member(net).ok();
        let b = g.buffer();
        let where_ = self.where_name(g);
        let count = {
            let mut d = after.to_vec();
            d.sort();
            d.dedup();
            d.len()
        };
        for m in &joined {
            if Some(*m) == me {
                continue;
            }
            // Opening a query adds the peer; "bob has joined query with bob" is noise.
            if let GroupRef::Query(..) = g {
                continue;
            }
            // A new network member has no nick yet; its `Nick` message announces the join.
            if let GroupRef::Network(_) = g
                && !self.has_nick(net, m)
            {
                continue;
            }
            let nick = self.display_nick(net, m);
            let (kind, by) = match actor {
                Some(a) if a != *m => (ChangeKind::Added, Some((a, self.display_nick(net, &a)))),
                _ => (ChangeKind::Joined, None),
            };
            let c = local::change(kind, Some(*m), &nick, by, None, Some(count));
            let bot = self.bot_suffix(net, m);
            self.seam(&b, "-->", format!("{nick}{bot} has joined {where_}"), c);
        }
        let on_network: HashSet<MemberId> = match g {
            GroupRef::Network(_) => HashSet::new(),
            _ => self.network_members(net).unwrap_or_default().into_iter().collect(),
        };
        for m in &left {
            if Some(*m) == me {
                continue;
            }
            let who = self.display_nick(net, m);
            let kicked_by = kicks.iter().find(|(r, _)| r == m).map(|(_, by)| *by);
            let cascade = kicked_by.is_some() && !matches!(g, GroupRef::Network(_)) && !on_network.contains(m);
            if cascade {
                // SPEC §7.4: taken out because they're no longer on the network; whoever's
                // client committed it is not "the remover".
                let why = "no longer on the network";
                let text = format!("{who} was removed from {where_} ({why})");
                if !self.settle_seam(&b, m, ChangeKind::Removed, Some(text.clone()), count) {
                    let c = local::change(ChangeKind::Removed, Some(*m), &who, None, Some(why.into()), Some(count));
                    self.seam(&b, "<--", text, c);
                }
            } else if let Some(by) = kicked_by {
                let reason = self.kick_reasons.remove(m);
                let byn = self.display_nick(net, &by);
                let c = local::change(ChangeKind::Removed, Some(*m), &who, Some((by, byn.clone())), reason, Some(count));
                self.seam(&b, "<--", format!("{who} was removed from {where_} by {byn}"), c);
            } else if !self.settle_seam(&b, m, ChangeKind::Left, None, count) {
                // Their own leave, committed by someone (SPEC §8.7).
                let c = local::change(ChangeKind::Left, Some(*m), &who, None, None, Some(count));
                self.seam(&b, "<--", format!("{who} has left {where_}"), c);
            }
            if let GroupRef::Network(_) = g {
                self.removing_seams(net, *m, kicked_by);
            }
        }
        if let GroupRef::Network(_) = g {
            self.members_changed_all(net);
        } else {
            self.emit(Event::MembersChanged(b));
        }
    }

    /// C16: `m` is off the network: each channel of mine they're still in says the cascade
    /// is taking them out (SPEC §7.4) until that commit lands.
    fn removing_seams(&mut self, net: NetworkId, m: MemberId, by: Option<MemberId>) {
        let Ok(n) = self.net(net) else { return };
        let chans: Vec<ChannelId> = n.channels.iter().map(cid).collect();
        let who = self.display_nick(net, &m);
        let by = by.map(|b| (b, self.display_nick(net, &b)));
        for c in chans {
            let g = GroupRef::Channel(net, c);
            let Ok(grp) = self.load_gref(&g) else { continue };
            if !member_ids(&grp).contains(&m) {
                continue;
            }
            let where_ = self.where_name(&g);
            let why = "no longer on the network";
            let ch = local::change(ChangeKind::Removing, Some(m), &who, by.clone(), Some(why.into()), None);
            self.seam(&g.buffer(), "<--", format!("removing {who} from {where_}\u{2026} ({why})"), ch);
        }
    }

    fn has_nick(&self, net: NetworkId, m: &MemberId) -> bool {
        self.net(net)
            .map(|n| n.nicks.iter().any(|(x, _)| x == m))
            .unwrap_or(false)
    }

    /// Forget a channel/query locally (removed, parted, or superseded).
    fn drop_group_local(&mut self, g: &GroupRef, why: &str) -> Result<()> {
        self.drop_group_local_by(g, why, None)
    }

    /// [`Self::drop_group_local`], naming who removed me if someone did.
    fn drop_group_local_by(&mut self, g: &GroupRef, why: &str, by: Option<MemberId>) -> Result<()> {
        let gid = self.grec(g)?.group_id.0.clone();
        if let Ok(mut grp) = self.load_group(&gid) {
            let _ = grp.delete(self.provider.storage());
        }
        let b = g.buffer();
        let where_ = self.where_name(g);
        match g {
            GroupRef::Network(n) => {
                // Removed from the network: forget it (C4).
                let name = self.where_name(g);
                self.drop_network_local(*n, &format!("you are no longer on {name} ({why})"));
                return Ok(());
            }
            GroupRef::Channel(n, c) => {
                self.net_mut(*n)?.channels.retain(|x| cid(x) != *c);
            }
            GroupRef::Query(n, p) => {
                self.net_mut(*n)?.queries.retain(|x| &x.peer != p);
            }
            GroupRef::Devices(n) => {
                self.net_mut(*n)?.devices = None;
                self.dirty = true;
                return Ok(());
            }
        }
        self.dirty = true;
        let net = g.net();
        let me = self.my_member(net).ok();
        let nick = me.map(|m| self.display_nick(net, &m)).unwrap_or_default();
        let c = if why.starts_with("you were removed") {
            let by = by.map(|b| (b, self.display_nick(net, &b)));
            local::change(ChangeKind::Removed, me, &nick, by, None, None)
        } else {
            local::change(ChangeKind::Left, me, &nick, None, Some(why.to_string()), None)
        };
        self.seam(&b, "<--", format!("left {where_} ({why})"), c);
        self.emit(Event::BufferClosed(b));
        // The channel's buffer just closed, so a removal would go unseen: say it where the
        // user still looks.
        if why.starts_with("you were removed") {
            self.notice(&BufferId::Network(g.net()), "<--", format!("left {where_} ({why})"));
        }
        Ok(())
    }

    async fn publish_join_info(&mut self, g: &GroupRef) -> Result<()> {
        let GroupRef::Channel(net, id) = g else {
            return Ok(());
        };
        let Some(ch) = self.channel(*net, id).cloned() else {
            return Ok(());
        };
        if ch.closed {
            return Ok(());
        }
        let Some(ns) = self.net(*net)?.network_secret.clone() else {
            return Ok(());
        };
        let js = kdf::channel_join_secret(&ns, &ch.group.group_id.0);
        // Invite-only: nobody publishes the group's GroupInfo, so only members can add
        // people (SPEC §8.1a). The lock is the group's own word on it, ordered with its
        // commits: a member that hasn't seen the directory's update yet has merged the lock
        // before it can commit after it, so it doesn't republish either.
        if self.dir_meta(*net, &ch.group.group_id.0).invite_only {
            return Ok(());
        }
        let group = self.load_group(&ch.group.group_id.0)?;
        if invite_locked(group.extensions()) {
            return Ok(());
        }
        let t = self.transport_for_net(*net)?;
        let signer = self.signer(*net)?;
        let gi = group
            .export_group_info(self.provider.crypto(), &signer, true)
            .map_err(mls)?;
        // The epoch's join key goes with it (SPEC §8.1): the joiner signs its external
        // commit with it. The member key stays with the members.
        let ek = epoch_keys_full(&group, &self.provider)?;
        let p = Payload::EpochJoinInfo {
            group_info: to_bytes(&gi)?,
            epoch: group.epoch().as_u64(),
            member_key: ek.member_pub(),
            join_key: ek.join.clone(),
            epoch_seal: ek.keys.seal.clone(),
        };
        let k = kdf::join_keys(&js);
        t.put_slot(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?)
            .await?;
        Ok(())
    }

    // ----- key packages -----

    fn parse_kp(&self, bytes: &[u8]) -> Result<KeyPackage> {
        let kpin: KeyPackageIn = match parse_msg(bytes)?.extract() {
            MlsMessageBodyIn::KeyPackage(k) => k,
            _ => return Err(ClientError::Mls("expected a key package".into())),
        };
        let kp = kpin
            .validate(self.provider.crypto(), ProtocolVersion::Mls10)
            .map_err(mls)?;
        if kp.ciphersuite() != CS {
            return Err(ClientError::Mls("key package has wrong ciphersuite".into()));
        }
        // A Welcome is encrypted to the init key; a truncated one panics libcrux (treecheck).
        if !treecheck::key_package_ok(&kp) {
            return Err(ClientError::Mls("key package carries a key of the wrong length".into()));
        }
        Ok(kp)
    }

    fn snapshot(&self, net: NetworkId) -> Result<NetworkSnapshot> {
        let n = self.net(net)?;
        let not_ready = || ClientError::Invalid("network not ready".into());
        Ok(NetworkSnapshot {
            network_name: n.name.clone(),
            server_network: n.server_net.ok_or_else(not_ready)?,
            generation: n.generation,
            network_secret: n.network_secret.clone().ok_or_else(not_ready)?,
            write_key: n.write_key.clone().ok_or_else(not_ready)?,
            nicks: n.nicks.clone(),
            ops: n.ops.clone(),
            channels: n.directory.clone(),
        })
    }

    // ===================================================================================
    // applying application messages
    // ===================================================================================

    fn apply_app(&mut self, g: &GroupRef, sender: &LeafId, gid: &[u8], bytes: &[u8]) {
        let Ok(msg) = AppMessage::decode(bytes) else {
            return;
        };
        let net = g.net();
        match (g, msg.body) {
            (GroupRef::Devices(_), body) => self.apply_devices_body(net, &sender.sig, msg.ts_ms, body),
            (_, AppBody::WakeCap(c)) => self.apply_wake_cap(g, sender.member, Some(&sender.sig), msg.ts_ms, c),
            (_, AppBody::WakeSender { pk }) => self.apply_wake_sender(g, sender, pk),
            (_, AppBody::EpochSeen(claims)) => self.hear_epochs(g, sender.member, claims),
            // Never stored or shown as a line (SPEC §8.13).
            (_, AppBody::Activity { text, thread }) => self.apply_activity(g, sender.member, msg.ts_ms, text, thread),
            (GroupRef::Network(_), AppBody::Avatar(a)) => self.apply_avatar(net, sender.member, a),
            (_, AppBody::Avatar(_)) => {}
            // Devices group only.
            (_, AppBody::NetworkOrder { .. } | AppBody::ChannelLayout { .. }) => {}
            (_, body) => {
                let id = kdf::msg_id(gid, &sender.member, bytes);
                // From another of my devices: mine too (SPEC §3.2).
                let mine = self.my_member(net).is_ok_and(|me| me == sender.member);
                // A bot that says something is done with what it was doing there.
                let says = matches!(body, AppBody::Privmsg { .. } | AppBody::Action { .. } | AppBody::File(_));
                self.apply_body(g, sender.member, id, msg.ts_ms, body, mine);
                if says {
                    self.clear_activity(&g.buffer(), sender.member);
                }
            }
        }
    }

    /// Apply an app message body from `sender` (also used for local echo with `mine`).
    fn apply_body(
        &mut self,
        g: &GroupRef,
        sender: MemberId,
        id: MsgId,
        ts_ms: u64,
        body: AppBody,
        mine: bool,
    ) {
        let b = g.buffer();
        let net = g.net();
        self.dirty = true;
        match body {
            body @ (AppBody::Privmsg { .. } | AppBody::Action { .. }) => {
                let (kind, text, reply_to) = match body {
                    AppBody::Action { text, reply_to } => (Kind::Action, text, reply_to),
                    AppBody::Privmsg { text, reply_to } => (Kind::Privmsg, text, reply_to),
                    _ => unreachable!(),
                };
                if text.len() > names::MAX_TEXT_LEN {
                    return;
                }
                let state = if mine && self.queue_mark.remove(&id) {
                    StoredState::Pending
                } else {
                    StoredState::Sent
                };
                self.push_line(
                    &b,
                    StoredLine {
                        id: Some(id),
                        from: Some(sender),
                        nick: short_hex(&sender),
                        ts_ms,
                        kind,
                        text,
                        reply_to,
                        edited: false,
                        reactions: vec![],
                        mine,
                        state,
                        file: None,
                        change: None,
                        sent_ms: None,
                        roster: None,
                    },
                );
            }
            AppBody::File(f) => self.apply_file(g, sender, id, ts_ms, f, mine),
            AppBody::WakeCap(c) => self.apply_wake_cap(g, sender, None, ts_ms, c),
            AppBody::Edit { target, text } => {
                if text.len() > names::MAX_TEXT_LEN {
                    return;
                }
                self.ensure_hist(&b);
                let h = self.hist.get_mut(&b).unwrap();
                if let Some(l) = h
                    .lines
                    .iter_mut()
                    .find(|l| l.id == Some(target) && l.from == Some(sender))
                {
                    l.text = text;
                    l.edited = true;
                    h.dirty = true;
                    if let Some(cl) = self.render_id(&b, &target) {
                        self.emit(Event::LineUpdated(cl));
                    }
                }
            }
            AppBody::Reaction {
                target,
                emoji,
                remove,
            } => {
                if emoji.is_empty()
                    || emoji.len() > names::MAX_REACTION_LEN
                    || emoji.chars().any(char::is_control)
                {
                    return;
                }
                self.ensure_hist(&b);
                let h = self.hist.get_mut(&b).unwrap();
                if let Some(l) = h.lines.iter_mut().find(|l| l.id == Some(target)) {
                    let full = l.reactions.len() >= names::MAX_REACTIONS_PER_LINE;
                    match l.reactions.iter_mut().find(|(e, _)| *e == emoji) {
                        Some((_, who)) => {
                            who.retain(|m| *m != sender);
                            if !remove {
                                who.push(sender);
                            }
                        }
                        None if !remove && !full => l.reactions.push((emoji, vec![sender])),
                        None => {}
                    }
                    l.reactions.retain(|(_, w)| !w.is_empty());
                    h.dirty = true;
                    if let Some(cl) = self.render_id(&b, &target) {
                        self.emit(Event::LineUpdated(cl));
                    }
                }
            }
            AppBody::Topic { topic } => {
                if topic.len() > names::MAX_TOPIC_LEN {
                    return;
                }
                // One line, no controls or format chars: a newline in a topic rendered as
                // separate system notices in the terminal client (review L2).
                let topic = names::strip_unsafe(&topic);
                let Ok(n) = self.net_mut(net) else { return };
                match g {
                    GroupRef::Channel(_, c) => {
                        if let Some(ch) = n.channels.iter_mut().find(|x| cid(x) == *c) {
                            ch.topic = topic.clone();
                        }
                    }
                    GroupRef::Query(_, p) => {
                        if let Some(q) = n.queries.iter_mut().find(|x| &x.peer == p) {
                            q.topic = topic.clone();
                        }
                    }
                    GroupRef::Network(_) | GroupRef::Devices(_) => return,
                }
                let nick = self.display_nick(net, &sender);
                self.notice(&b, "--", format!("{nick} has changed the topic to: {topic}"));
                self.emit(Event::Topic {
                    buffer: b,
                    topic,
                    by: Some(nick),
                });
            }
            AppBody::Part { reason } => {
                // My other device parting (it leaves a channel I leave too, or the network
                // on its own) isn't me leaving: this buffer closes or carries on as mine.
                if self.my_member(net).is_ok_and(|me| me == sender) {
                    return;
                }
                let reason = reason
                    .filter(|r| r.len() <= names::MAX_REASON_LEN)
                    .map(|r| names::strip_unsafe(&r));
                let nick = self.display_nick(net, &sender);
                let where_ = self.where_name(g);
                let r = reason.as_ref().map(|r| format!(" ({r})")).unwrap_or_default();
                // C16: in progress until someone commits their self-remove (SPEC §8.7).
                let c = local::change(ChangeKind::Leaving, Some(sender), &nick, None, reason, None);
                self.seam(&b, "<--", format!("{nick} has left {where_}{r}"), c);
            }
            body @ (AppBody::Hook(_) | AppBody::HookKey(_) | AppBody::HookRemove { .. } | AppBody::HookAsk { .. }) => {
                if let GroupRef::Channel(..) = g {
                    self.apply_hook_body(g, sender, body);
                }
            }
            body => {
                if let GroupRef::Network(_) = g {
                    self.apply_network_body(net, sender, body);
                }
            }
        }
    }

    fn apply_network_body(&mut self, net: NetworkId, sender: MemberId, body: AppBody) {
        let b = BufferId::Network(net);
        let Ok(n) = self.net(net) else { return };
        let me = n.my_member;
        match body {
            AppBody::Nick { nick } => {
                if names::validate_nick(&nick).is_err() {
                    return;
                }
                let had = n.nicks.iter().any(|(m, _)| *m == sender);
                let old = self.display_nick(net, &sender);
                let before = self.nick_map(net);
                {
                    let n = self.net_mut(net).unwrap();
                    n.nicks.retain(|(m, _)| *m != sender);
                    n.nicks.push((sender, nick.clone()));
                    if sender == me {
                        n.my_nick = nick;
                    }
                }
                let new = self.display_nick(net, &sender);
                if !had && sender != me {
                    let where_ = self.net(net).map(|n| n.name.clone()).unwrap_or_default();
                    // People, not leaves: a member on several devices is one reader.
                    let count = self.group_size(&GroupRef::Network(net));
                    let c = local::change(ChangeKind::Joined, Some(sender), &new, None, None, count);
                    self.seam(&b, "-->", format!("{new} has joined {where_}"), c);
                    // The joiner can't read what I said before its Welcome. Say again that
                    // this client knows about several devices (SPEC §3.2), on the next pass,
                    // so the joiner can link a device of its own.
                    if let Ok(n) = self.net_mut(net)
                        && (n.md_announced || n.rc_announced || n.bot_announced || n.avatar_announced)
                    {
                        n.md_announced = false;
                        n.rc_announced = false;
                        n.bot_announced = false;
                        n.avatar_announced = false;
                        self.dirty = true;
                    }
                } else if had && old != new {
                    self.notice(&b, "--", format!("{old} is now known as {new}"));
                }
                self.refresh_nicks(net, &before);
                self.members_changed_all(net);
                // C18: a compared nick with a key I didn't compare.
                self.check_compared(net, sender);
            }
            AppBody::ChannelAnnounce(a) => {
                let name = names::normalize_channel(&a.name);
                if names::validate_channel(&name).is_err()
                    || name != a.name
                    || a.created_by != sender
                    || a.group_id.len() != 16
                    || a.topic.len() > names::MAX_TOPIC_LEN
                {
                    return;
                }
                let n = self.net_mut(net).unwrap();
                let name_taken = n.directory.iter().any(|c| c.name == a.name);
                // Entries are bound to their group: a re-announce of a renamed channel may
                // still carry its old name (sent by a client that missed the rename).
                match n.directory.iter_mut().find(|c| c.group_id == a.group_id) {
                    Some(existing) => {
                        // Only the creator may update an entry, and only its topic.
                        if existing.created_by == sender {
                            existing.topic = a.topic;
                        } else {
                            return;
                        }
                    }
                    None if name_taken => return,
                    None => {
                        // A closed channel of mine may have this name too: they are different
                        // channels, and the closed one shows its tag (SPEC §8.2a).
                        n.directory.push(a);
                        let nick = self.display_nick(net, &sender);
                        self.notice(&b, "--", format!("{nick} created channel {name}"));
                    }
                }
                self.emit(Event::DirectoryChanged(net));
            }
            AppBody::ChannelRetire { name } => {
                if !n.ops.contains(&sender) {
                    return;
                }
                let n = self.net_mut(net).unwrap();
                let gone: Vec<Vec<u8>> = n
                    .directory
                    .iter()
                    .filter(|c| c.name == name)
                    .map(|c| c.group_id.clone())
                    .collect();
                n.directory.retain(|c| c.name != name);
                n.dir_meta.retain(|m| !gone.contains(&m.group_id));
                self.emit(Event::DirectoryChanged(net));
            }
            AppBody::Op { member, grant } => {
                if !n.ops.contains(&sender) {
                    return;
                }
                // Every client sees the same log, so this is deterministic: a de-op that
                // would leave the network without an op is ignored. The sender-side guard in
                // `set_op` can't catch two ops de-opping each other in the same window.
                if !grant && n.ops.len() == 1 && n.ops[0] == member {
                    return;
                }
                // Op status goes with membership (SPEC §7.4): a grant to someone who isn't
                // in the network group is ignored, so `ops` can't be bloated with made-up
                // IDs and a grant can't be parked for a member who hasn't joined yet.
                if grant
                    && !self
                        .network_members(net)
                        .is_ok_and(|members| members.contains(&member))
                {
                    return;
                }
                {
                    let n = self.net_mut(net).unwrap();
                    n.ops.retain(|m| *m != member);
                    if grant {
                        n.ops.push(member);
                    }
                }
                let by = self.display_nick(net, &sender);
                let who = self.display_nick(net, &member);
                let mode = if grant { "+o" } else { "-o" };
                self.notice(&b, "--", format!("{by} sets mode {mode} {who}"));
                self.members_changed_all(net);
            }
            AppBody::StateSnapshot(s) => {
                // Only a joiner that hasn't bootstrapped yet, and only from the member whose
                // Welcome matched the link's fingerprint (review H3).
                if n.network_secret.is_some() || n.snapshot_from != Some(sender) {
                    return;
                }
                let mut name = names::strip_unsafe(&s.network_name);
                name.truncate(
                    (0..=names::MAX_NETWORK_NAME_LEN.min(name.len()))
                        .rev()
                        .find(|i| name.is_char_boundary(*i))
                        .unwrap_or(0),
                );
                if name.trim().is_empty() {
                    name = "(unnamed network)".into();
                }
                let before = self.nick_map(net);
                // Ops must be members: the snapshot is the inviter's word, the group is fact.
                let members = self
                    .load_gref(&GroupRef::Network(net))
                    .map(|g| member_ids(&g))
                    .unwrap_or_default();
                let n = self.net_mut(net).unwrap();
                n.name = name;
                n.network_secret = Some(s.network_secret);
                // The verified inviter's word over the JoinAccept's (anyone with the link).
                n.server_net = Some(s.server_network);
                n.generation = s.generation;
                n.write_key = Some(s.write_key);
                n.key_registered = true;
                let mine: Vec<(MemberId, String)> = std::mem::take(&mut n.nicks);
                n.nicks = s.nicks;
                for (m, k) in mine {
                    if !n.nicks.iter().any(|(x, _)| *x == m) {
                        n.nicks.push((m, k));
                    }
                }
                n.ops = Vec::new();
                for m in s.ops {
                    if members.contains(&m) && !n.ops.contains(&m) {
                        n.ops.push(m);
                    }
                }
                // Same checks as a ChannelAnnounce; the first entry of a name or group wins.
                let mut dir: Vec<ChannelAnnouncement> = Vec::new();
                for a in s.channels {
                    let ok = names::validate_channel(&a.name).is_ok()
                        && a.group_id.len() == 16
                        && a.topic.len() <= names::MAX_TOPIC_LEN
                        && !dir.iter().any(|d| d.name == a.name || d.group_id == a.group_id);
                    if ok {
                        dir.push(a);
                    }
                }
                // Channels announced in this epoch before the snapshot arrived (prescan,
                // §7.2) are newer than the snapshot: keep them, like the nicks above.
                for a in std::mem::take(&mut n.directory) {
                    if !dir.iter().any(|d| d.name == a.name || d.group_id == a.group_id) {
                        dir.push(a);
                    }
                }
                n.directory = dir;
                n.meta_snapshot_open = true;
                n.former_snapshot_open = true;
                n.recovery_snapshot_open = true;
                self.emit(Event::DirectoryChanged(net));
                self.refresh_nicks(net, &before);
                self.members_changed_all(net);
            }
            AppBody::FormerMembersSnapshot(former) => {
                // Only right after the inviter's snapshot, only from the inviter. Merged:
                // a removal this joiner saw itself in the meantime stays.
                if !n.former_snapshot_open || n.snapshot_from != Some(sender) {
                    return;
                }
                let members = self.network_members(net).unwrap_or_default();
                let n = self.net_mut(net).unwrap();
                n.former_snapshot_open = false;
                for m in former {
                    // The inviter's word against the group: a current member isn't former.
                    if !members.contains(&m) && !n.former_members.contains(&m) {
                        n.former_members.push(m);
                    }
                }
                self.dirty = true;
            }
            AppBody::ChannelUpdate(u) => self.apply_channel_update(net, sender, u),
            AppBody::MultiDevice => {
                let n = self.net_mut(net).unwrap();
                if !n.multi_device.contains(&sender) {
                    n.multi_device.push(sender);
                }
            }
            AppBody::Bot { about } => {
                if about.len() > rainshadow_proto::app::MAX_BOT_ABOUT {
                    return;
                }
                self.learn_bot(net, sender, Some(names::strip_unsafe(&about)));
            }
            body @ (AppBody::RecoveryCapable
            | AppBody::RecoveryBinding(_)
            | AppBody::RecoveryAuth(_)
            | AppBody::RecoverySnapshot(_)) => self.apply_recovery_body(net, sender, body),
            AppBody::ChannelMetaSnapshot(metas) => {
                // Only right after the inviter's snapshot, only from the inviter.
                if !n.meta_snapshot_open || n.snapshot_from != Some(sender) {
                    return;
                }
                let n = self.net_mut(net).unwrap();
                n.meta_snapshot_open = false;
                let mut keep: Vec<ChannelMeta> = Vec::new();
                for m in metas {
                    let ok = (m.group.is_empty() || names::validate_channel_group(&m.group).is_ok())
                        && n.directory.iter().any(|d| d.group_id == m.group_id)
                        && !keep.iter().any(|k| k.group_id == m.group_id);
                    if ok {
                        keep.push(m);
                    }
                }
                n.dir_meta = keep;
                self.emit(Event::DirectoryChanged(net));
            }
            _ => {}
        }
    }

    /// `ChannelUpdate` (SPEC §8.1a): the entry's creator or a network op renames a listed
    /// channel, changes its mode or its group. Applied whole or not at all, in network-log
    /// order, so every member ends up with the same directory.
    fn apply_channel_update(&mut self, net: NetworkId, sender: MemberId, u: ChannelUpdate) {
        let Ok(n) = self.net(net) else { return };
        let Some(entry) = n.directory.iter().find(|d| d.group_id == u.group_id).cloned() else {
            return;
        };
        if entry.created_by != sender && !n.ops.contains(&sender) {
            return;
        }
        if let Some(name) = &u.name {
            let taken = n
                .directory
                .iter()
                .any(|d| d.name == *name && d.group_id != u.group_id);
            if names::validate_channel(name).is_err()
                || names::normalize_channel(name) != *name
                || taken
            {
                return;
            }
        }
        if let Some(g) = &u.group
            && !g.is_empty()
            && names::validate_channel_group(g).is_err()
        {
            return;
        }
        let before = self.dir_meta(net, &u.group_id);
        let mut meta = before.clone();
        if let Some(io) = u.invite_only {
            meta.invite_only = io;
        }
        if let Some(g) = u.group {
            meta.group = g;
        }
        let old_name = entry.name.clone();
        let new_name = u.name.filter(|x| *x != old_name);
        {
            let n = self.net_mut(net).unwrap();
            n.dir_meta.retain(|m| m.group_id != u.group_id);
            if meta.invite_only || !meta.group.is_empty() {
                n.dir_meta.push(meta.clone());
            }
            if let Some(nn) = &new_name
                && let Some(d) = n.directory.iter_mut().find(|d| d.group_id == u.group_id)
            {
                d.name = nn.clone();
            }
        }
        self.dirty = true;
        let by = self.display_nick(net, &sender);
        let shown = new_name.clone().unwrap_or_else(|| old_name.clone());
        let mut notes = Vec::new();
        if let Some(nn) = &new_name {
            notes.push(format!("{by} renamed {old_name} to {nn}"));
        }
        if meta.invite_only != before.invite_only {
            notes.push(if meta.invite_only {
                format!("{by} made {shown} invite-only (members /invite others)")
            } else {
                format!("{by} opened {shown}: anyone on the network can /join it")
            });
        }
        if meta.group != before.group {
            notes.push(if meta.group.is_empty() {
                format!("{by} took {shown} out of its group")
            } else {
                format!("{by} filed {shown} under {}", meta.group)
            });
        }
        // My channel bound to this entry, if I'm in it. A rename changes only its name: the
        // buffer, its history and queued messages are keyed by group ID (SPEC §8.2a). A
        // closed channel of mine with the new name is no clash: it shows its tag.
        let mine = self.net(net).ok().and_then(|n| {
            n.channels
                .iter()
                .find(|c| !c.closed && c.group.group_id.0 == u.group_id)
                .map(cid)
        });
        match mine {
            Some(id) => {
                let b = BufferId::Channel {
                    network: net,
                    id,
                };
                if let Some(nn) = &new_name {
                    if let Ok(n) = self.net_mut(net)
                        && let Some(c) = n.channels.iter_mut().find(|c| cid(c) == id)
                    {
                        c.name = nn.clone();
                    }
                    if let Some(bi) = self.buffer_info(&b) {
                        self.emit(Event::BufferRenamed {
                            from: b.clone(),
                            to: bi,
                        });
                    }
                }
                for t in notes {
                    self.notice(&b, "--", t);
                }
                if let Some(bi) = self.buffer_info(&b) {
                    self.emit(Event::BufferUpdated(bi));
                }
            }
            None => {
                let nb = BufferId::Network(net);
                for t in notes {
                    self.notice(&nb, "--", t);
                }
            }
        }
        self.emit(Event::DirectoryChanged(net));
    }

    // ===================================================================================
    // polling
    // ===================================================================================

    pub async fn poll_pass(&mut self) {
        self.cur_errors.clear();
        // Drop pending joins for networks we're already on (made before the duplicate check
        // existed, or the first join completed while a second was waiting).
        let dups: Vec<(Secret32, String)> = self
            .state
            .pending_joins
            .iter()
            .filter_map(|p| Some((p.invite_secret.clone(), self.network_with_inviter(&p.inviter_fp)?.0)))
            .collect();
        for (secret, name) in dups {
            self.state.pending_joins.retain(|p| p.invite_secret != secret);
            self.dirty = true;
            self.emit(Event::Status {
                buffer: BufferId::Status,
                text: format!("dropped a pending join: you're already on {name}"),
            });
        }
        let pjs: Vec<Secret32> = self
            .state
            .pending_joins
            .iter()
            .map(|p| p.invite_secret.clone())
            .collect();
        for s in pjs {
            let offline = self
                .state
                .pending_joins
                .iter()
                .find(|p| p.invite_secret == s)
                .is_some_and(|p| self.is_offline(&p.server_url));
            if offline {
                continue;
            }
            if let Err(e) = self.poll_pending_join(&s).await {
                self.report(Some(BufferId::Status), &e);
            }
        }
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for n in nets {
            if self.net(n).is_ok_and(|r| self.is_offline(&r.server_url)) {
                continue;
            }
            self.poll_network(n).await;
        }
        self.flush_outbox().await;
        self.after_pass_commits().await;
        self.apply_pending_parts().await;
        self.device_sync_upkeep().await;
        self.push_upkeep().await;
        self.sweep_activity();
        self.prefetch.clear();
        self.prev_errors = std::mem::take(&mut self.cur_errors);
        self.save_or_report();
    }

    async fn poll_network(&mut self, net: NetworkId) {
        let nb = Some(BufferId::Network(net));
        if let Err(e) = self.sync_group(&GroupRef::Network(net)).await {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_err() {
            return; // left or removed during the sync
        }
        // Key first: after a rotation the KP top-up and republishing need the new key.
        if let Err(e) = self.key_upkeep(net).await {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_err() {
            return;
        }
        if let Err(e) = self.maintain_network(net).await {
            self.report(nb.clone(), &e);
        }
        if let Err(e) = self.poll_invites(net).await {
            self.report(nb.clone(), &e);
        }
        if let Err(e) = self.poll_welcomes(net).await {
            self.report(nb.clone(), &e);
        }
        let Ok(n) = self.net(net) else { return };
        let mut groups: Vec<GroupRef> = n
            .channels
            .iter()
            .map(|c| GroupRef::Channel(net, cid(c)))
            .collect();
        groups.extend(n.queries.iter().map(|q| GroupRef::Query(net, q.peer)));
        if n.devices.is_some() {
            groups.push(GroupRef::Devices(net));
        }
        for g in groups {
            if self.grec(&g).is_err() {
                continue;
            }
            if let Err(e) = self.sync_group(&g).await {
                self.report(Some(g.buffer()), &e);
            }
        }
        if let Err(e) = self.cascade(net).await {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_ok()
            && let Err(e) = self.invite_only_upkeep(net).await
        {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_ok()
            && let Err(e) = self.remove_ghost_leaves(net).await
        {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_ok()
            && let Err(e) = self.sweep_siblings(net).await
        {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_ok()
            && let Err(e) = self.join_cap_upkeep(net).await
        {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_ok()
            && let Err(e) = self.epoch_gossip_upkeep(net).await
        {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_ok()
            && let Err(e) = self.hook_upkeep(net).await
        {
            self.report(nb.clone(), &e);
        }
        if self.net(net).is_ok()
            && let Err(e) = self.hook_ask_upkeep(net).await
        {
            self.report(nb, &e);
        }
    }

    /// Commit pending proposals: only self-removes from /part are ever stored (SPEC §8.4a).
    async fn after_pass_commits(&mut self) {
        for g in self.all_grefs() {
            if self.net(g.net()).is_ok_and(|r| self.is_offline(&r.server_url)) {
                continue;
            }
            let has = match self.load_gref(&g) {
                Ok(grp) => grp.has_pending_proposals(),
                Err(_) => false,
            };
            if !has {
                continue;
            }
            let r = self
                .commit_with(&g, |grp, p, s| {
                    if !grp.has_pending_proposals() {
                        return Ok(None);
                    }
                    let (c, w, _) = grp.commit_to_pending_proposals(p, s).map_err(mls)?;
                    Ok(Some((c, w)))
                })
                .await;
            if let Err(e) = r {
                self.report(Some(g.buffer()), &e);
            }
        }
    }

    /// Bootstrap after joining (nick + KPs) and keep the KP store topped up.
    async fn maintain_network(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.network_secret.is_none() {
            return Ok(());
        }
        if !n.bootstrapped {
            let nick = n.my_nick.clone();
            let joined = n.joined_via_invite;
            let linked = n.linked_device;
            let me = self.my_member(net)?;
            if linked {
                // Another device of mine: my nick is already in the snapshot (SPEC §3.2).
                let nick = self.net(net)?.nicks.iter().find(|(m, _)| *m == me).map(|(_, k)| k.clone());
                if let Some(nick) = nick {
                    self.net_mut(net)?.my_nick = nick;
                }
            } else {
                let (id, _) = self
                    .send_app(&GroupRef::Network(net), AppBody::Nick { nick: nick.clone() })
                    .await?;
                self.apply_body(
                    &GroupRef::Network(net),
                    me,
                    id,
                    now_ms(),
                    AppBody::Nick { nick },
                    true,
                );
            }
            self.announce_multi_device(net).await?;
            self.announce_bot(net).await?;
            self.announce_recovery_capable(net).await?;
            self.deposit_device_kps(net, KP_TARGET, true).await?;
            {
                let n = self.net_mut(net)?;
                n.bootstrapped = true;
                n.last_kp_check_ms = now_ms();
            }
            self.dirty = true;
            if !linked {
                // First use: suggest a recovery key (SPEC §3.3).
                self.suggest_recovery(net);
            }
            if joined {
                let bi = self.buffer_info(&BufferId::Network(net));
                if let Some(bi) = bi {
                    self.emit(Event::BufferOpened(bi));
                }
                let name = self.net(net)?.name.clone();
                let text = if linked {
                    let nick = self.net(net)?.my_nick.clone();
                    format!("joined network {name} as {nick}: this device is now one of yours there")
                } else {
                    format!("joined network {name}")
                };
                self.notice(&BufferId::Network(net), "--", text);
                let info = self.network_info(net)?;
                self.emit(Event::NetworkJoined(info));
            }
            return Ok(());
        }
        if !n.md_announced {
            // Upgraded from before devices existed.
            self.announce_multi_device(net).await?;
        }
        self.announce_bot(net).await?;
        self.announce_avatar(net).await?;
        self.recovery_pass(net).await?;
        self.migrate_kp_stores(net)?;
        let n = self.net(net)?;
        if now_ms().saturating_sub(n.last_kp_check_ms) > KP_CHECK_MS {
            self.top_up_kps(net).await?;
            self.net_mut(net)?.last_kp_check_ms = now_ms();
            self.dirty = true;
        }
        Ok(())
    }

    async fn poll_invites(&mut self, net: NetworkId) -> Result<()> {
        // Expired invites are gone on the server too (SPEC §7.2).
        let now = now_ms();
        let n = self.net_mut(net)?;
        let before = n.invites.len();
        n.invites
            .retain(|i| i.used || i.expires_ms == 0 || i.expires_ms > now);
        if n.invites.len() != before {
            self.dirty = true;
        }
        let invites: Vec<InviteRec> = self
            .net(net)?
            .invites
            .iter()
            .filter(|i| !i.used)
            .cloned()
            .collect();
        if invites.is_empty() {
            return Ok(());
        }
        let url = self.net(net)?.server_url.clone();
        let t = self.raw_link(&url)?;
        for inv in invites {
            let mut cur = inv.cursor.clone();
            let (page, _, _) = self.fetch_page(&t, &cur.mailbox, cur.cursor).await?;
            let mut request = None;
            let mut recovery = None;
            for e in page.entries {
                let mine = cur.my_seqs.contains(&e.seq);
                cur.advance(e.seq);
                if mine {
                    continue;
                }
                match seal::open(&cur.seal, &cur.mailbox, &e.sealed) {
                    Ok(Payload::JoinRequest { key_package, nick }) if inv.recovery.is_none() => {
                        request = Some((key_package, nick));
                        break;
                    }
                    Ok(Payload::RecoveryRequest { key_package, auth, nick }) if inv.recovery.is_some() => {
                        recovery = Some((key_package, auth, nick));
                        break;
                    }
                    _ => {}
                }
            }
            self.set_invite_cursor(net, &inv.secret, cur)?;
            if let Some((kp, auth, nick)) = recovery {
                self.handle_recovery_request(net, &inv.secret, &kp, auth, &nick).await?;
                continue;
            }
            match request {
                // Admitted only once the user types its confirmation code (SPEC §3.2).
                Some((kp, name)) if inv.device => {
                    self.note_device_request(net, &inv.secret, &kp, &name).await?;
                }
                Some((kp, nick)) => self.handle_join_request(net, &inv.secret, &kp, &nick).await?,
                None => {}
            }
        }
        Ok(())
    }

    fn set_invite_cursor(&mut self, net: NetworkId, s: &Secret32, cur: MailboxCursor) -> Result<()> {
        if let Some(i) = self.net_mut(net)?.invites.iter_mut().find(|i| &i.secret == s) {
            i.cursor = cur;
        }
        self.dirty = true;
        Ok(())
    }

    /// SPEC §7.2: joiners must advertise device support. Always on outside tests.
    fn require_device_capable(&self) -> bool {
        #[cfg(test)]
        return !self.t_admit_pre_devices;
        #[cfg(not(test))]
        true
    }

    async fn handle_join_request(
        &mut self,
        net: NetworkId,
        secret: &Secret32,
        kp_bytes: &[u8],
        nick: &str,
    ) -> Result<()> {
        let kp = self.parse_kp(kp_bytes)?;
        // SPEC §7.2: a client from before devices would fork off a network where members
        // have several.
        if self.require_device_capable() && !device_capable(kp.leaf_node()) {
            return Err(ClientError::NotPermitted(format!(
                "ignored a join request from {nick}: their rainshadow predates several devices \
                 per member and would drop off this network. Ask them to update, then invite again"
            )));
        }
        let w = self
            .commit_with(&GroupRef::Network(net), |g, p, s| {
                let (c, w, _) = g.add_members(p, s, std::slice::from_ref(&kp)).map_err(mls)?;
                Ok(Some((c, Some(w))))
            })
            .await?;
        let welcome = w.flatten().ok_or(ClientError::Mls("no welcome produced".into()))?;
        // First app message of the new epoch: the snapshot (SPEC §7.2).
        #[cfg(test)]
        let skip = std::mem::take(&mut self.t_skip_snapshot);
        #[cfg(not(test))]
        let skip = false;
        if !skip {
            let snap = self.snapshot(net)?;
            self.send_app(&GroupRef::Network(net), AppBody::StateSnapshot(snap))
                .await?;
            // What the snapshot's directory entries can't carry (SPEC §8.1a).
            let meta = self.net(net)?.dir_meta.clone();
            if !meta.is_empty() {
                self.send_app(&GroupRef::Network(net), AppBody::ChannelMetaSnapshot(meta))
                    .await?;
            }
            self.send_former_members(net).await?;
            self.send_recovery_snapshot(net).await?;
        }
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
        // Used up: the link is worthless from now on (best effort; it expires anyway).
        let _ = t.t.revoke_invite(&k.mailbox, &kdf::invite_key(secret)).await;
        if let Some(i) = self.net_mut(net)?.invites.iter_mut().find(|i| &i.secret == secret) {
            i.used = true;
            i.cursor.my_seqs.insert(seq);
        }
        self.dirty = true;
        // C20: my note says who the invite was for (local only).
        let note = self
            .invite_note(net, &crate::store::secret_handle(secret))
            .map(|n| format!(" (the invite for {n})"))
            .unwrap_or_default();
        self.notice(
            &BufferId::Network(net),
            "--",
            format!("invite accepted: {nick} is joining{note}"),
        );
        // Their fingerprint, here and now: the inviter should compare it with the person
        // out loud and mark it (C18). `nick` is what they asked for; the roster shows them
        // as their short id until their nick announcement lands (`shown_as`), and that is
        // what `whois` / `mark_compared` take in the meantime.
        let leaf = kp.leaf_node();
        let fingerprint = kdf::identity_fingerprint(&[leaf.signature_key().as_slice().to_vec()]);
        let my_fingerprint = kdf::fingerprint(&self.net(net)?.sig_pub.0);
        self.notice(
            &BufferId::Network(net),
            "--",
            format!(
                "compare fingerprints with {nick} out loud, then mark them as compared. \
                 Theirs: {}. Yours: {}",
                fingerprint.grouped(),
                my_fingerprint.grouped()
            ),
        );
        if let Some(member) = member_id_of(leaf.credential()) {
            self.emit(Event::InviteAdmitted(InviteAdmittedInfo {
                network: net,
                member,
                nick: nick.to_string(),
                shown_as: self.display_nick(net, &member),
                fingerprint,
                my_fingerprint,
                note: self.invite_note(net, &crate::store::secret_handle(secret)),
            }));
        }
        Ok(())
    }

    async fn poll_pending_join(&mut self, secret: &Secret32) -> Result<()> {
        let Some(pj) = self
            .state
            .pending_joins
            .iter()
            .find(|p| &p.invite_secret == secret)
            .cloned()
        else {
            return Ok(());
        };
        let t = self.raw_link(&pj.server_url)?;
        let mut cur = pj.cursor.clone();
        for _ in 0..MAX_PAGES {
            let (page, _, _) = self.fetch_page(&t, &cur.mailbox, cur.cursor).await?;
            let more = page.more && !page.entries.is_empty();
            for e in page.entries {
                let mine = cur.my_seqs.contains(&e.seq);
                cur.advance(e.seq);
                if mine {
                    continue;
                }
                match seal::open(&cur.seal, &cur.mailbox, &e.sealed) {
                    Ok(Payload::JoinAccept { welcome, network }) => {
                        if self.try_accept_network_welcome(&pj, &welcome, network).await? {
                            return Ok(());
                        }
                    }
                    Ok(Payload::LinkChallenge { key, nonce }) if pj.device && key == pj.sig_pub.0 => {
                        self.note_link_challenge(secret, &nonce);
                    }
                    _ => {}
                }
            }
            if !more {
                break;
            }
        }
        if let Some(p) = self
            .state
            .pending_joins
            .iter_mut()
            .find(|p| &p.invite_secret == secret)
        {
            p.cursor = cur;
            self.dirty = true;
        }
        Ok(())
    }

    /// Returns true if the pending join is finished (joined or aborted).
    async fn try_accept_network_welcome(
        &mut self,
        pj: &PendingJoin,
        bytes: &[u8],
        network: ServerNetId,
    ) -> Result<bool> {
        let MlsMessageBodyIn::Welcome(w) = parse_msg(bytes)?.extract() else {
            return Ok(false);
        };
        // An earlier join from this inviter that never got its snapshot (the inviter went
        // away between the Add commit and the snapshot) still holds that network's group,
        // and OpenMLS refuses to stage a Welcome for a group it already has. It never
        // counted as "on the network" (§7.2): this fresh invite replaces it, MLS state
        // included.
        let stale: Vec<NetworkId> = self
            .state
            .networks
            .iter()
            .filter(|n| n.network_secret.is_none())
            .map(|n| NetworkId::from(n.id))
            .filter(|id| {
                self.binding(*id).ok().is_some_and(|b| {
                    b.values()
                        .flatten()
                        .any(|k| kdf::fingerprint(k) == pj.inviter_fp)
                })
            })
            .collect();
        for id in stale {
            self.drop_network_local(id, "replaced an unfinished join with this invite");
        }
        let staged = match self.stage_welcome(w) {
            Ok(Some(s)) => s,
            _ => return Ok(false), // not for us (someone else used the link)
        };
        let sender = staged.welcome_sender().map_err(mls)?;
        let fp = kdf::fingerprint(sender.signature_key().as_slice());
        let inviter = member_id_of(sender.credential());
        // Anyone holding the link can post a JoinAccept. Ignore ones that aren't from the
        // inviter in the link and keep waiting (our KP is last-resort, so staging a bogus
        // Welcome didn't consume it). SPEC §7.2, security review L1.
        // A device link: the Welcome must come from my own identity's device (SPEC §3.2).
        let wrong_identity = pj.device && inviter != Some(pj.member);
        if fp != pj.inviter_fp || inviter.is_none() || wrong_identity {
            self.emit(Event::Status {
                buffer: BufferId::Status,
                text: "ignored a JoinAccept that was not from the inviter in the link \
                       (fingerprint mismatch); still waiting"
                    .into(),
            });
            return Ok(false);
        }
        if staged.group_context().ciphersuite() != CS {
            return Ok(false);
        }
        self.state
            .pending_joins
            .retain(|p| p.invite_secret != pj.invite_secret);
        self.dirty = true;
        let joined = NetworkJoin {
            server_url: pj.server_url.clone(),
            server_net: network,
            member: pj.member,
            sig_pub: pj.sig_pub.clone(),
            nick: pj.nick.clone(),
            name: "(joining)".into(),
            inviter: inviter.expect("checked above"),
            device: pj.device.then_some(pj.inviter_fp),
            recover: pj.recover,
        };
        self.adopt_network_welcome(staged, joined).await?;
        Ok(true)
    }

    /// Become a member of the network a staged Welcome lets me into: record it and
    /// bootstrap (SPEC §7.2; §3.2 when it's another device of mine adding this one).
    async fn adopt_network_welcome(&mut self, staged: StagedWelcome, j: NetworkJoin) -> Result<()> {
        let group = self.keep_if_tree_ok(staged.into_group(&self.provider).map_err(mls)?)?;
        let gid = group.group_id().as_slice().to_vec();
        let id = NetworkId(
            gid.as_slice()
                .try_into()
                .map_err(|_| ClientError::Mls("network group id must be 16 bytes".into()))?,
        );
        if self.net_idx(id).is_ok() {
            return Ok(());
        }
        let keys = epoch_secret(&group, &self.provider)?;
        self.state.networks.push(NetworkRec {
            id: id.into(),
            name: j.name,
            server_url: j.server_url,
            my_member: j.member,
            sig_pub: j.sig_pub,
            my_nick: j.nick,
            server_net: Some(j.server_net),
            generation: 0,
            network_secret: None,
            write_key: None,
            prev_write_key: None,
            key_registered: false,
            prev_secret: None,
            prev_secret_until_ms: 0,
            prev_welcome_cursor: 0,
            republish_joins: false,
            last_key_check_ms: 0,
            rekey_at_ms: None,
            nicks: vec![],
            ops: vec![],
            directory: vec![],
            group: GroupRec {
                group_id: B64(gid),
                cur: MailboxCursor::for_epoch(keys),
                prev: None,
                prev_until_ms: 0,
                legacy: None,
                wake: Default::default(),
            },
            channels: vec![],
            queries: vec![],
            invites: vec![],
            welcome_cursor: 0,
            bootstrapped: false,
            joined_via_invite: true,
            last_kp_check_ms: 0,
            snapshot_from: Some(j.inviter),
            dir_meta: Vec::new(),
            meta_snapshot_open: false,
            devices: None,
            multi_device: vec![],
            md_announced: false,
            bots: vec![],
            bot_announced: false,
            avatars: vec![],
            avatar_announced: false,
            kps_lock_capable: true,
            device_names: vec![],
            linked_device: j.device.is_some(),
            history_wanted: j.device.map(|_| now_ms().saturating_sub(devsync::HISTORY_DEFAULT_MS)),
            linked_by: j.device,
            history_requests: vec![],
            parted: vec![],
            device_ids: vec![],
            id_announced: false,
            silent_since: vec![],
            former_members: vec![],
            former_snapshot_open: false,
            former_nicks: vec![],
            unmatched_welcomes: 0,
            recovery: vec![],
            recovery_auths: vec![],
            recovery_capable: vec![],
            rc_announced: false,
            recovery_snapshot_open: false,
            recovery_bind_ms: 0,
            epoch_gossip: Default::default(),
            join_floods: vec![],
            kp: crate::store::KpState { owned: true, ..Default::default() },
        });
        self.dirty = true;
        if j.recover {
            self.notice(
                &BufferId::Network(id),
                "--",
                "recovery accepted: this device is now the only one holding your identity here".into(),
            );
        }
        self.sync_group(&GroupRef::Network(id)).await?;
        self.maintain_network(id).await?;
        Ok(())
    }

    async fn poll_welcomes(&mut self, net: NetworkId) -> Result<()> {
        let n = self.net(net)?;
        if n.prev_secret.is_some() && now_ms() > n.prev_secret_until_ms {
            let n = self.net_mut(net)?;
            n.prev_secret = None;
            n.prev_welcome_cursor = 0;
            self.dirty = true;
        }
        if self.net(net)?.network_secret.is_none() {
            return Ok(());
        }
        for (r, k, cursor) in self.welcome_inboxes(net) {
            self.poll_welcome_inbox(net, r, k, cursor).await?;
        }
        self.retire_inboxes(net)
    }

    async fn poll_welcome_inbox(&mut self, net: NetworkId, r: InboxRef, k: MailboxKeys, mut cursor: u64) -> Result<()> {
        let t = self.transport_for_net(net)?;
        for _ in 0..MAX_PAGES {
            let (page, _, _) = self.fetch_page(&t, &k.mailbox, cursor).await?;
            let more = page.more && !page.entries.is_empty();
            for e in page.entries {
                cursor = e.seq;
                self.set_inbox_cursor(net, &r, cursor)?;
                if let Ok(Payload::GroupWelcome { welcome }) = seal::open(&k.seal, &k.mailbox, &e.sealed)
                    && let Err(err) = self.accept_group_welcome(net, &welcome).await {
                        self.report(Some(BufferId::Network(net)), &err);
                    }
            }
            if !more {
                break;
            }
        }
        Ok(())
    }

    /// A Welcome in my inbox matched none of my KeyPackages. With several devices that is
    /// routine (it was for a sibling's KeyPackage, SPEC §3.2). With one device every
    /// Welcome here should match, so this one was to a KeyPackage of mine that an earlier
    /// Welcome already used up: OpenMLS deletes the private key when a Welcome to it is
    /// staged, before any check of ours. A server that hands one KeyPackage to two
    /// claimers burns the honest invite this way while the inviter believes it arrived.
    /// Count it, tell the user (once per pass), and refill the stores.
    async fn unmatched_welcome(&mut self, net: NetworkId) {
        if self.my_device_keys(net).len() > 1 {
            return;
        }
        let Ok(n) = self.net_mut(net) else { return };
        n.unmatched_welcomes = n.unmatched_welcomes.saturating_add(1);
        let count = n.unmatched_welcomes;
        self.dirty = true;
        let b = BufferId::Network(net);
        let key = format!("{b:?}|unmatched welcome");
        if !self.cur_errors.contains(&key) && !self.prev_errors.contains(&key) {
            self.notice(
                &b,
                "--",
                format!(
                    "ignored an invitation to a group this device could not open ({count} so far \
                     on this network): the KeyPackage it was for had already been used up. If \
                     someone just invited you somewhere and it didn't arrive, the server may \
                     have handed one of your KeyPackages to two inviters; ask to be invited \
                     again. Fresh KeyPackages were deposited"
                ),
            );
        }
        self.cur_errors.insert(key);
        if let Err(e) = self.top_up_kps(net).await {
            self.report(Some(b), &e);
        }
    }

    async fn accept_group_welcome(&mut self, net: NetworkId, bytes: &[u8]) -> Result<()> {
        let MlsMessageBodyIn::Welcome(w) = parse_msg(bytes)?.extract() else {
            return Ok(());
        };
        let Some(staged) = self.stage_welcome(w)? else {
            self.unmatched_welcome(net).await;
            return Ok(());
        };
        if staged.group_context().ciphersuite() != CS {
            return Err(ClientError::NotPermitted(
                "ignored a Welcome for a group without the X-Wing ciphersuite".into(),
            ));
        }
        // The sender, and every leaf of the group, must be the network member it claims to
        // be (member ID bound to one of that member's device keys). SPEC §3, review C1.
        let sl = staged.welcome_sender().map_err(mls)?;
        let sender_leaf = leaf_id(sl.credential(), sl.signature_key().as_slice())
            .ok_or(ClientError::Mls("welcome sender has no member id".into()))?;
        self.require_bound(net, &sender_leaf, "the Welcome's sender")?;
        let sender = sender_leaf.member;
        let me = self.my_member(net)?;
        let mut seen: Vec<MemberId> = Vec::new();
        let mut keys: Vec<Vec<u8>> = Vec::new();
        for m in staged.members() {
            let l = leaf_id(&m.credential, &m.signature_key)
                .ok_or(ClientError::Mls("group member has no member id".into()))?;
            self.require_bound(net, &l, "a member of the offered group")?;
            if keys.contains(&l.sig) {
                return Err(ClientError::NotPermitted(
                    "ignored a Welcome to a group with a duplicated member".into(),
                ));
            }
            keys.push(l.sig);
            if !seen.contains(&l.member) {
                seen.push(l.member);
            }
        }
        if !seen.contains(&me) {
            return Err(ClientError::Mls("welcome does not contain me".into()));
        }
        if !treecheck::members_ok(staged.members()) {
            return Err(ClientError::NotPermitted(
                "ignored a Welcome to a group with an encryption key of the wrong length".into(),
            ));
        }
        let gid = staged.group_context().group_id().as_slice().to_vec();
        if self
            .all_grefs()
            .iter()
            .any(|g| self.grec(g).map(|r| r.group_id.0 == gid).unwrap_or(false))
        {
            return Ok(());
        }
        // My other device put me back into a channel I just left here: it hasn't seen my
        // `Parted` yet (SPEC §3.2).
        if sender == me && self.recently_parted(net, &gid) {
            return Ok(());
        }
        let from_sibling = sender == me;
        let by = if from_sibling { "your other device".to_string() } else { self.display_nick(net, &sender) };
        // What the group is comes from inside MLS (set by its creator, agreed by every
        // member), never from the envelope (SPEC §8.2, review M1).
        let Some(label) = group_label(staged.group_context().extensions()) else {
            return Err(ClientError::NotPermitted(format!(
                "{by} sent a Welcome to a group without a valid label; ignored"
            )));
        };
        match label {
            GroupLabel::Channel { name, closed } => {
                if names::normalize_channel(&name) != name || names::validate_channel(&name).is_err() {
                    return Err(ClientError::NotPermitted(format!(
                        "{by} sent a Welcome to a channel with an invalid name; ignored"
                    )));
                }
                let Some(id) = ChannelId::from_slice(&gid) else {
                    return Err(ClientError::NotPermitted(format!(
                        "{by} sent a Welcome to a channel with a malformed group ID; ignored"
                    )));
                };
                // Channels are their groups, not their names: a Welcome is never refused
                // because I'm already in a channel of that name (that refusal would tell
                // the inviter so, SPEC §8.2a). An open channel must be the directory entry
                // of this very group (review H4), found by group ID: a renamed channel keeps
                // the label of its first name, and the directory says what it's called now
                // (SPEC §8.1a). A closed one needs nothing from the directory: it shows its
                // tag, so it can't pass for a listed channel of the same name.
                let by_gid = self.net(net)?.directory.iter().find(|c| c.group_id == gid).cloned();
                let (name, dir) = match by_gid {
                    Some(d) if !closed => (d.name.clone(), Some(d)),
                    None if closed => (name, None),
                    None => {
                        return Err(ClientError::NotPermitted(format!(
                            "{by} invited you to {name}, which isn't in the directory; ignored"
                        )));
                    }
                    Some(_) => {
                        return Err(ClientError::NotPermitted(format!(
                            "{by} invited you to a secret group posing as a listed one; ignored"
                        )));
                    }
                };
                let group = self.keep_if_tree_ok(staged.into_group(&self.provider).map_err(mls)?)?;
                let keys = epoch_secret(&group, &self.provider)?;
                self.net_mut(net)?.channels.push(ChannelRec {
                    name: name.clone(),
                    group: GroupRec {
                        group_id: B64(gid),
                        cur: MailboxCursor::for_epoch(keys),
                        prev: None,
                        prev_until_ms: 0,
                        legacy: None,
                        wake: Default::default(),
                    },
                    closed,
                    topic: dir.as_ref().map(|d| d.topic.clone()).unwrap_or_default(),
                    hooks: vec![],
                    hooks_announce_ms: 0,
                });
                self.dirty = true;
                let b = BufferId::Channel {
                    network: net,
                    id,
                };
                if let Some(bi) = self.buffer_info(&b) {
                    self.emit(Event::BufferOpened(bi));
                }
                let shown = self.channel_display(net, &id).unwrap_or(name);
                let my_nick = self.display_nick(net, &me);
                let count = self.group_size(&GroupRef::Channel(net, id));
                let text = if from_sibling {
                    format!("{shown} added to this device (you're in it on your other device)")
                } else {
                    format!("{by} invited you to {shown}")
                };
                let c = local::change(ChangeKind::Added, Some(me), &my_nick, Some((sender, by.clone())), None, count);
                self.seam(&b, "-->", text, c);
                self.sync_group(&GroupRef::Channel(net, id)).await?;
                if from_sibling {
                    self.want_history_after_sibling_add(net);
                }
                Ok(())
            }
            GroupLabel::Query => {
                // Two members, each with any number of devices (SPEC §3.2). The sender is
                // the peer, or my own device bringing this one into our query.
                let peer = seen.iter().copied().find(|m| *m != me);
                let Some(peer) = peer.filter(|p| seen.len() == 2 && (sender == *p || from_sibling)) else {
                    return Err(ClientError::NotPermitted(
                        "ignored a query Welcome that isn't exactly you and the sender".into(),
                    ));
                };
                let existing = self
                    .net(net)?
                    .queries
                    .iter()
                    .find(|q| q.peer == peer)
                    .cloned();
                if let Some(ex) = &existing {
                    // One query group per peer, the same one on every device of both
                    // members (SPEC §8.3): of two groups with this peer, the one with the
                    // lower group ID wins, whoever created it and whoever delivered the
                    // Welcome. The ID is the one thing every party sees the same way (a
                    // sibling's Welcome may be a sweep into a group the peer made, so
                    // neither the sender nor "I created mine" says who made which).
                    if gid >= ex.group.group_id.0 {
                        return Ok(());
                    }
                    tracing::debug!(
                        target: "rainshadow",
                        "replacing the query group with {} by one with a lower ID",
                        self.display_nick(net, &peer)
                    );
                    if let Ok(mut old) = self.load_group(&ex.group.group_id.0) {
                        let _ = old.delete(self.provider.storage());
                    }
                    self.net_mut(net)?.queries.retain(|q| q.peer != peer);
                }
                let group = self.keep_if_tree_ok(staged.into_group(&self.provider).map_err(mls)?)?;
                let keys = epoch_secret(&group, &self.provider)?;
                self.net_mut(net)?.queries.push(QueryRec {
                    peer,
                    group: GroupRec {
                        group_id: B64(gid),
                        cur: MailboxCursor::for_epoch(keys),
                        prev: None,
                        prev_until_ms: 0,
                        legacy: None,
                        wake: Default::default(),
                    },
                    topic: String::new(),
                    created_by_me: false,
                    // A replacement keeps the buffer closed if I had closed it.
                    hidden: existing.as_ref().is_some_and(|q| q.hidden),
                });
                self.dirty = true;
                let b = BufferId::Query {
                    network: net,
                    peer,
                };
                if existing.is_none()
                    && let Some(bi) = self.buffer_info(&b)
                {
                    self.emit(Event::BufferOpened(bi));
                }
                self.sync_group(&GroupRef::Query(net, peer)).await?;
                if from_sibling {
                    self.want_history_after_sibling_add(net);
                }
                Ok(())
            }
            GroupLabel::Devices => {
                if seen != [me] {
                    return Err(ClientError::NotPermitted(
                        "ignored a devices group that holds someone else".into(),
                    ));
                }
                self.accept_devices_group(net, staged, gid).await
            }
        }
    }

    // ===================================================================================
    // public operations (called from api::Client)
    // ===================================================================================

    /// Check a server (`GET /v2/info`) and remember it as in use. Servers are added
    /// implicitly by creation and invite links (SPEC §7).
    async fn ensure_server(&mut self, url: &str) -> Result<ServerEntry> {
        let url = url.trim().trim_end_matches('/').to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(ClientError::Invalid("server url must start with http(s)://".into()));
        }
        let t = self.transport_for(&url)?;
        let info = t.info().await?;
        let added = !self.state.servers.iter().any(|s| s.url == url);
        if added {
            self.state.servers.push(ServerRec {
                url: url.clone(),
                ttl_secs: info.ttl_secs,
                version: None,
                info_ms: 0,
            });
        }
        self.record_info(&url, &info);
        self.dirty = true;
        self.mark_online(&url);
        if added {
            self.emit(Event::Status {
                buffer: BufferId::Status,
                text: format!("using server {url} (retention {} days)", info.ttl_secs / 86400),
            });
        }
        Ok(ServerEntry {
            url,
            ttl_secs: info.ttl_secs,
            version: info.version,
        })
    }

    pub fn servers(&self) -> Vec<ServerEntry> {
        self.state.servers.iter().map(server_entry).collect()
    }

    /// Remember what `GET /v2/info` said about a server (retention, release); announce a
    /// change with [`Event::ServerUpdated`].
    pub(crate) fn record_info(&mut self, url: &str, info: &ServerInfo) {
        let Some(s) = self.state.servers.iter_mut().find(|s| s.url == url) else { return };
        let changed = s.ttl_secs != info.ttl_secs || s.version != info.version;
        s.ttl_secs = info.ttl_secs;
        s.version = info.version.clone();
        s.info_ms = now_ms();
        self.dirty = true;
        if changed {
            let e = server_entry(s);
            self.emit(Event::ServerUpdated(e));
        }
    }

    /// Note that `GET /v2/info` was tried just now, whatever it said, so an answer that is
    /// neither usable nor "unreachable" (a 500, say) isn't retried every pass.
    pub(crate) fn touch_info(&mut self, url: &str) {
        if let Some(s) = self.state.servers.iter_mut().find(|s| s.url == url) {
            s.info_ms = now_ms();
        }
    }

    /// Point everything that uses server `from` at `to`: the same server reached at a new
    /// URL, e.g. once it is behind HTTPS (SPEC §6.7). Checked first: `to` must answer as a
    /// rainshadow server and know each moved network's write key, so a typo or a different
    /// server changes nothing. The check sends a hash of each key's stored hash
    /// (`kdf::key_probe`), never the key: nothing has proved `to` is our server yet. A server
    /// from before the probe endpoint existed is refused unless `force`, which falls back to
    /// the old check with the live key. Returns how many networks moved.
    pub async fn move_server(&mut self, from: &str, to: &str, force: bool) -> Result<usize> {
        let norm = |u: &str| u.trim().trim_end_matches('/').to_string();
        let (from, to) = (norm(from), norm(to));
        if from == to {
            return Err(ClientError::Invalid("that's the same URL".into()));
        }
        let nets: Vec<(String, ServerNetId, Option<Secret32>)> = self
            .state
            .networks
            .iter()
            .filter(|n| n.server_url == from)
            .filter_map(|n| Some((n.name.clone(), n.server_net?, n.write_key.clone())))
            .collect();
        let pending = self.state.pending_joins.iter().filter(|p| p.server_url == from).count();
        if nets.is_empty() && pending == 0 && !self.state.servers.iter().any(|s| s.url == from) {
            return Err(ClientError::Invalid(format!("nothing uses {from}")));
        }
        let t = self.transport_for(&to)?;
        let info = t.info().await?;
        for (name, net, key) in &nets {
            let Some(key) = key else { continue };
            let not_ours = || {
                ClientError::Invalid(format!(
                    "{to} doesn't know network {name}: it isn't the server at {from}"
                ))
            };
            let probe = kdf::key_probe(&kdf::key_hash(key.as_bytes()));
            match t.key_probe(net, probe).await {
                Ok(true) => {}
                Ok(false) => return Err(not_ours()),
                Err(TransportError::Unsupported) if force => {
                    // An older server, and the user accepted showing it the keys.
                    match t.key_status(net, key).await {
                        Ok(_) => {}
                        Err(TransportError::Unauthorized) => return Err(not_ours()),
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(TransportError::Unsupported) => {
                    return Err(ClientError::Invalid(format!(
                        "{to} runs an older rainshadow-server that can only check a network's \
                         key by seeing it. If you're sure it is the server at {from}, re-run \
                         `/server move {from} {to} --force` to send the keys anyway"
                    )));
                }
                Err(e) => return Err(e.into()),
            }
        }
        for n in self.state.networks.iter_mut().filter(|n| n.server_url == from) {
            n.server_url = to.clone();
        }
        for p in self.state.pending_joins.iter_mut().filter(|p| p.server_url == from) {
            p.server_url = to.clone();
        }
        self.state.servers.retain(|s| s.url != from && s.url != to);
        self.state.servers.push(ServerRec {
            url: to.clone(),
            ttl_secs: info.ttl_secs,
            version: info.version.clone(),
            info_ms: now_ms(),
        });
        self.transports.remove(&from);
        self.conn.remove(&from);
        self.dirty = true;
        self.mark_online(&to);
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!("moved {} network(s) from {from} to {to}", nets.len()),
        });
        Ok(nets.len())
    }

    /// SPEC §7.1: redeem the owner's creation link for a new network.
    pub async fn create_network(&mut self, link: &str, name: &str, nick: &str) -> Result<NetworkId> {
        let link = CreateLink::parse(link)?;
        names::validate_network_name(name)?;
        names::validate_nick(nick)?;
        let server = link.server_url();
        self.require_online(&server, "/network create")?;
        self.ensure_server(&server).await?;
        let me = MemberId::random();
        let signer = SignatureKeyPair::new(SignatureScheme::ED25519).map_err(mls)?;
        signer.store(self.provider.storage()).map_err(mls)?;
        let cred = CredentialWithKey {
            credential: BasicCredential::new(me.0.to_vec()).into(),
            signature_key: signer.public().into(),
        };
        let grec = self.new_group_with(&signer, cred, None)?;
        let id = NetworkId(grec.group_id.0.as_slice().try_into().unwrap());
        // Generation 0 from the new group's epoch; the server learns only the key's hash.
        let (network_secret, write_key) = rotation_keys(&self.load_group(&grec.group_id.0)?, &self.provider)?;
        let t = self.transport_for(&server)?;
        let server_net = match t.create_network(&link.ticket, kdf::key_hash(&write_key.0)).await {
            Ok(n) => n,
            Err(e) => {
                // Nothing kept: forget the group we made.
                if let Ok(mut g) = self.load_group(&grec.group_id.0) {
                    let _ = g.delete(self.provider.storage());
                }
                return Err(e.into());
            }
        };
        self.state.networks.push(NetworkRec {
            id: id.into(),
            name: name.to_string(),
            server_url: server,
            my_member: me,
            sig_pub: B64(signer.to_public_vec()),
            my_nick: nick.to_string(),
            server_net: Some(server_net),
            generation: 0,
            network_secret: Some(network_secret),
            write_key: Some(write_key),
            prev_write_key: None,
            key_registered: true,
            prev_secret: None,
            prev_secret_until_ms: 0,
            prev_welcome_cursor: 0,
            republish_joins: false,
            last_key_check_ms: now_ms(),
            rekey_at_ms: None,
            nicks: vec![(me, nick.to_string())],
            ops: vec![me],
            directory: vec![],
            group: grec,
            channels: vec![],
            queries: vec![],
            invites: vec![],
            welcome_cursor: 0,
            bootstrapped: false,
            joined_via_invite: false,
            last_kp_check_ms: 0,
            snapshot_from: None,
            dir_meta: Vec::new(),
            meta_snapshot_open: false,
            devices: None,
            multi_device: vec![],
            md_announced: false,
            bots: vec![],
            bot_announced: false,
            avatars: vec![],
            avatar_announced: false,
            kps_lock_capable: true,
            device_names: vec![],
            linked_device: false,
            history_wanted: None,
            linked_by: None,
            history_requests: vec![],
            parted: vec![],
            device_ids: vec![],
            id_announced: false,
            silent_since: vec![],
            former_members: vec![],
            former_snapshot_open: false,
            former_nicks: vec![],
            unmatched_welcomes: 0,
            recovery: vec![],
            recovery_auths: vec![],
            recovery_capable: vec![],
            rc_announced: false,
            recovery_snapshot_open: false,
            recovery_bind_ms: 0,
            epoch_gossip: Default::default(),
            join_floods: vec![],
            kp: crate::store::KpState { owned: true, ..Default::default() },
        });
        self.dirty = true;
        let g = GroupRef::Network(id);
        self.send_app(&g, AppBody::Nick { nick: nick.to_string() })
            .await?;
        let snap = self.snapshot(id)?;
        self.send_app(&g, AppBody::StateSnapshot(snap)).await?;
        self.announce_multi_device(id).await?;
        self.announce_recovery_capable(id).await?;
        self.deposit_device_kps(id, KP_TARGET, true).await?;
        {
            let n = self.net_mut(id)?;
            n.bootstrapped = true;
            n.last_kp_check_ms = now_ms();
        }
        let b = BufferId::Network(id);
        if let Some(bi) = self.buffer_info(&b) {
            self.emit(Event::BufferOpened(bi));
        }
        self.notice(
            &b,
            "--",
            format!("network {name} created; you are @{nick}. Invite people with /network invite"),
        );
        // First use: suggest a recovery key (SPEC §3.3).
        self.suggest_recovery(id);
        Ok(id)
    }

    /// SPEC §7.2: a single-use invite whose key may append to its mailbox only.
    pub async fn create_invite(&mut self, net: NetworkId) -> Result<String> {
        let n = self.net(net)?;
        if !n.ops.contains(&n.my_member) {
            return Err(ClientError::NotPermitted("only ops can invite to the network".into()));
        }
        if !n.bootstrapped {
            return Err(ClientError::Invalid("network not ready yet".into()));
        }
        self.require_online_net(net, "/network invite")?;
        let secret = Secret32::random();
        let fp = kdf::fingerprint(&n.sig_pub.0);
        let link = InviteLink::new(&n.server_url, secret.clone(), fp)?;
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
            INVITE_TTL_SECS,
        )
        .await?;
        self.net_mut(net)?.invites.push(InviteRec {
            created_ms: now_ms(),
            secret,
            cursor: MailboxCursor::new(k),
            used: false,
            expires_ms: now_ms() + INVITE_TTL_SECS * 1000,
            device: false,
            recovery: None,
            link_requests: vec![],
        });
        self.dirty = true;
        Ok(link.to_url())
    }

    pub async fn join_network(&mut self, link: &str, nick: &str) -> Result<()> {
        names::validate_nick(nick)?;
        let link = InviteLink::parse(link)?;
        self.require_online(&link.server_url(), "joining a network")?;
        if let Some((name, inviter)) = self.network_with_inviter(&link.inviter_fp) {
            return Err(ClientError::Invalid(format!(
                "you're already on {name} (this invite is from {inviter})"
            )));
        }
        if self.state.pending_joins.iter().any(|p| p.inviter_fp == link.inviter_fp) {
            return Err(ClientError::Invalid(
                "a join for this network is already waiting for the inviter to accept".into(),
            ));
        }
        let url = link.server_url();
        self.ensure_server(&url).await?;
        let me = MemberId::random();
        let signer = SignatureKeyPair::new(SignatureScheme::ED25519).map_err(mls)?;
        signer.store(self.provider.storage()).map_err(mls)?;
        let cred = CredentialWithKey {
            credential: BasicCredential::new(me.0.to_vec()).into(),
            signature_key: signer.public().into(),
        };
        // Last-resort, so staging a bogus Welcome (anyone with the link can post one)
        // doesn't consume it (review L1). The leaf must advertise the extension.
        let kp = KeyPackage::builder()
            .mark_as_last_resort()
            .leaf_node_capabilities(capabilities(&[ExtensionType::LastResort]))
            .build(CS, &self.provider, &signer, cred)
            .map_err(mls)?;
        let kp_bytes = to_bytes(&MlsMessageOut::from(kp.key_package().clone()))?;
        let k = kdf::invite_keys(&link.invite_secret);
        let p = Payload::JoinRequest {
            key_package: kp_bytes,
            nick: nick.to_string(),
        };
        let t = self.invite_link(&url, &link.invite_secret)?;
        let mut cursor = MailboxCursor::new(k.clone());
        match t.append(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p)?).await? {
            AppendOutcome::Appended { seq, .. } => {
                cursor.my_seqs.insert(seq);
            }
            AppendOutcome::CommitConflict { .. } => {}
        }
        self.state.pending_joins.push(PendingJoin {
            created_ms: now_ms(),
            server_url: url,
            invite_secret: link.invite_secret,
            inviter_fp: link.inviter_fp,
            member: me,
            sig_pub: B64(signer.to_public_vec()),
            nick: nick.to_string(),
            cursor,
            device: false,
            recover: false,
            link_code: None,
        });
        self.dirty = true;
        self.emit(Event::Status {
            buffer: BufferId::Status,
            text: format!(
                "join request sent; waiting for the inviter (fingerprint {}) to accept",
                link.inviter_fp.grouped()
            ),
        });
        Ok(())
    }

    fn network_info(&self, net: NetworkId) -> Result<NetworkInfo> {
        let n = self.net(net)?;
        let count = self
            .load_group(&n.group.group_id.0)
            .map(|g| distinct_members(&g))
            .unwrap_or(0);
        Ok(NetworkInfo {
            id: net,
            name: n.name.clone(),
            server_url: n.server_url.clone(),
            my_member: n.my_member,
            my_nick: Self::display_nick_in(n, &n.my_member),
            my_fingerprint: kdf::fingerprint(&n.sig_pub.0),
            i_am_op: n.ops.contains(&n.my_member),
            member_count: count,
            sort: self.network_sort(net),
        })
    }

    /// My networks, in my order (SPEC §8.10).
    pub fn networks(&self) -> Vec<NetworkInfo> {
        self.network_order()
            .into_iter()
            .filter_map(|n| self.network_info(n).ok())
            .collect()
    }

    pub async fn set_nick(&mut self, net: NetworkId, nick: &str) -> Result<()> {
        names::validate_nick(nick)?;
        self.require_online_net(net, "/nick")?;
        let body = AppBody::Nick {
            nick: nick.to_string(),
        };
        let g = GroupRef::Network(net);
        let (id, msg) = self.send_app(&g, body.clone()).await?;
        let me = self.my_member(net)?;
        self.apply_body(&g, me, id, msg.ts_ms, body, true);
        Ok(())
    }

    pub async fn set_op(&mut self, net: NetworkId, nick: &str, grant: bool) -> Result<()> {
        self.require_online_net(net, "/op")?;
        let n = self.net(net)?;
        if !n.ops.contains(&n.my_member) {
            return Err(ClientError::NotPermitted("you are not an op".into()));
        }
        // `member_by_nick` resolves among current network members only, so a grant can
        // never name someone who isn't in the group (receivers ignore one that does).
        let target = self.member_by_nick(net, nick)?;
        // A network with no op can't invite, kick or manage channels again, ever: the
        // last op stays one until someone else is made op.
        if !grant && n.ops.len() == 1 && n.ops[0] == target {
            return Err(ClientError::NotPermitted(
                "the last op can't be de-opped; make someone else an op first".into(),
            ));
        }
        let body = AppBody::Op {
            member: target,
            grant,
        };
        let g = GroupRef::Network(net);
        let (id, msg) = self.send_app(&g, body.clone()).await?;
        let me = self.my_member(net)?;
        self.apply_body(&g, me, id, msg.ts_ms, body, true);
        Ok(())
    }

    pub fn list_channels(&mut self, net: NetworkId) -> Result<Vec<ChannelInfo>> {
        let n = self.net(net)?;
        let me = n.my_member;
        let shown = channel_displays(n);
        let mut out: Vec<ChannelInfo> = Vec::new();
        // A directory entry is "joined" only if one of my channels is that very group:
        // closed channels of mine may share its name (SPEC §8.2a).
        let mine = |d: &ChannelAnnouncement| {
            n.channels
                .iter()
                .find(|c| !c.closed && c.group.group_id.0 == d.group_id)
        };
        let op = n.ops.contains(&me);
        for d in &n.directory {
            let joined = mine(d);
            let meta = self.dir_meta(net, &d.group_id);
            out.push(ChannelInfo {
                name: d.name.clone(),
                display: d.name.clone(),
                buffer: joined.map(|c| BufferId::Channel {
                    network: net,
                    id: cid(c),
                }),
                topic: joined.map(|c| c.topic.clone()).unwrap_or_else(|| d.topic.clone()),
                closed: false,
                joined: joined.is_some(),
                member_count: joined.and_then(|c| {
                    self.load_group(&c.group.group_id.0)
                        .ok()
                        .map(|g| distinct_members(&g))
                }),
                // Same test as kick and the commit policy: the directory entry for this
                // exact group names me as creator.
                i_created: d.created_by == me && joined.is_some(),
                invite_only: meta.invite_only,
                group: Some(meta.group).filter(|g| !g.is_empty()),
                can_manage: joined.is_some() && (op || d.created_by == me),
            });
        }
        for (c, display) in n.channels.iter().zip(shown) {
            let b = BufferId::Channel {
                network: net,
                id: cid(c),
            };
            if out.iter().any(|o| o.buffer.as_ref() == Some(&b)) {
                continue;
            }
            out.push(ChannelInfo {
                name: c.name.clone(),
                display,
                buffer: Some(b),
                topic: c.topic.clone(),
                closed: c.closed,
                joined: true,
                member_count: self
                    .load_group(&c.group.group_id.0)
                    .ok()
                    .map(|g| distinct_members(&g)),
                i_created: false,
                invite_only: false,
                group: None,
                can_manage: false,
            });
        }
        out.sort_by(|a, b| a.display.cmp(&b.display));
        Ok(out)
    }

    pub async fn create_channel(
        &mut self,
        net: NetworkId,
        name: &str,
        closed: bool,
    ) -> Result<BufferId> {
        let name = names::normalize_channel(name);
        names::validate_channel(&name)?;
        // Open names are unique (the directory). A closed channel is always a new one, even
        // if I'm in channels of that name: it shows its own tag (SPEC §8.2a).
        if !closed && self.open_channel_named(net, &name).is_some() {
            return Err(ClientError::Invalid(format!("you are already in {name}")));
        }
        self.require_online_net(net, "creating a channel")?;
        if !closed && self.net(net)?.directory.iter().any(|c| c.name == name) {
            return Err(ClientError::Invalid(format!(
                "{name} already exists in the directory; use /join {name}"
            )));
        }
        let grec = self.new_group(
            net,
            &GroupLabel::Channel {
                name: name.clone(),
                closed,
            },
        )?;
        // Closed channels get no join slot and no directory entry: no GroupInfo (which
        // carries the label) is ever published for them. An open one's join secret follows
        // the network secret (SPEC §8.1).
        let rec = ChannelRec {
            name: name.clone(),
            group: grec,
            closed,
            topic: String::new(),
            hooks: vec![],
            hooks_announce_ms: 0,
        };
        let id = cid(&rec);
        self.net_mut(net)?.channels.push(rec);
        self.dirty = true;
        let g = GroupRef::Channel(net, id);
        let b = g.buffer();
        if !closed {
            self.publish_join_info(&g).await?;
            let me = self.my_member(net)?;
            let gid = self.grec(&g)?.group_id.0.clone();
            let ann = ChannelAnnouncement {
                name: name.clone(),
                topic: String::new(),
                created_by: me,
                group_id: gid,
            };
            let ng = GroupRef::Network(net);
            let body = AppBody::ChannelAnnounce(ann);
            let (id, msg) = self.send_app(&ng, body.clone()).await?;
            self.apply_body(&ng, me, id, msg.ts_ms, body, true);
        }
        self.add_my_devices(&g).await;
        if let Some(bi) = self.buffer_info(&b) {
            self.emit(Event::BufferOpened(bi));
        }
        let mode = if closed { " (secret: not listed; members invite others)" } else { "" };
        let shown = self.channel_display(net, &id).unwrap_or(name);
        let me = self.my_member(net)?;
        let my_nick = self.display_nick(net, &me);
        let c = local::change(ChangeKind::Created, Some(me), &my_nick, Some((me, my_nick.clone())), None, Some(1));
        self.seam(&b, "-->", format!("you have created {shown}{mode}"), c);
        Ok(b)
    }

    pub async fn join_channel(&mut self, net: NetworkId, name: &str) -> Result<BufferId> {
        let name = names::normalize_channel(name);
        // `#name~tag` names one of my closed channels: switch to it.
        if name.contains(chantag::TAG_SEP) {
            return self.resolve_channel(net, &name);
        }
        names::validate_channel(&name)?;
        // A bare name is the open channel, whatever closed channels of that name I'm in.
        if let Some(c) = self.open_channel_named(net, &name) {
            return Ok(BufferId::Channel {
                network: net,
                id: cid(c),
            });
        }
        self.require_online_net(net, "/join")?;
        // Refresh the directory first.
        self.sync_group(&GroupRef::Network(net)).await?;
        let ann = self
            .net(net)?
            .directory
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .ok_or_else(|| ClientError::NoSuchChannel(name.clone()))?;
        if self.dir_meta(net, &ann.group_id).invite_only {
            return Err(ClientError::NotPermitted(format!(
                "{name} is invite-only: ask someone in it to /invite you"
            )));
        }
        let id = ChannelId::from_slice(&ann.group_id).ok_or_else(|| {
            ClientError::NotPermitted(format!("{name}'s directory entry has a malformed group ID"))
        })?;
        let b = BufferId::Channel {
            network: net,
            id,
        };
        let t = self.transport_for_net(net)?;
        let signer = self.signer(net)?;
        let cred = self.cred(net)?;
        let ns = self
            .net(net)?
            .network_secret
            .clone()
            .ok_or_else(|| ClientError::Invalid("network not ready".into()))?;
        let k = kdf::join_keys(&kdf::channel_join_secret(&ns, &ann.group_id));
        let mut capped = false;
        for attempt in 0..COMMIT_ATTEMPTS {
            capped = false;
            let sealed = t
                .get_slot(&k.mailbox)
                .await?
                .ok_or_else(|| ClientError::Invalid(format!("{name} has no join info yet")))?;
            let (group_info, writer, epoch_seal) = match seal::open(&k.seal, &k.mailbox, &sealed)? {
                Payload::EpochJoinInfo {
                    group_info,
                    member_key,
                    join_key,
                    epoch_seal,
                    ..
                } => (group_info, EpochWriter::joiner(member_key, join_key), epoch_seal),
                Payload::JoinInfo { .. } => {
                    return Err(ClientError::Invalid(format!(
                        "{name}'s join info is from an older release; try again once someone \
                         in it has been online with this one"
                    )));
                }
                _ => return Err(ClientError::Mls("unexpected join slot payload".into())),
            };
            let epoch_mailbox = writer.mailbox();
            let MlsMessageBodyIn::GroupInfo(vgi) = parse_msg(&group_info)?.extract() else {
                return Err(ClientError::Mls("join slot has no group info".into()));
            };
            // Every network member can write the join slot: only trust GroupInfo for the
            // group the directory names, with our ciphersuite (review H4, M3).
            if vgi.group_id().as_slice() != ann.group_id.as_slice() {
                return Err(ClientError::NotPermitted(format!(
                    "{name}'s join info is for a different group than the directory's; refusing"
                )));
            }
            if vgi.ciphersuite() != CS {
                return Err(ClientError::NotPermitted(format!(
                    "{name}'s join info uses a ciphersuite other than X-Wing; refusing"
                )));
            }
            // Building the external commit encrypts to the tree's keys and to the
            // GroupInfo's external_pub: check them all first.
            if !treecheck::group_info_ok(&vgi) {
                return Err(ClientError::NotPermitted(format!(
                    "{name}'s join info carries an encryption key of the wrong length; refusing"
                )));
            }
            let epoch = vgi.epoch().as_u64();
            let (mut group, bundle) = MlsGroup::external_commit_builder()
                .with_config(join_config())
                .build_group(&self.provider, vgi, cred.clone())
                .map_err(mls)?
                .leaf_node_parameters(
                    LeafNodeParameters::builder()
                        .with_capabilities(capabilities(&[]))
                        .build(),
                )
                .load_psks(self.provider.storage())
                .map_err(mls)?
                .build(
                    self.provider.rand(),
                    self.provider.crypto(),
                    &signer,
                    |_| true,
                )
                .map_err(mls)?
                .finalize(&self.provider)
                .map_err(mls)?;
            // The group must call itself an open channel (SPEC §8.2). Not compared: the
            // name, since a renamed channel keeps the label of its first name; the
            // directory's group ID (checked above) binds the name (§8.1a).
            if !matches!(
                group_label(group.extensions()),
                Some(GroupLabel::Channel { closed: false, .. })
            ) {
                let _ = group.delete(self.provider.storage());
                return Err(ClientError::NotPermitted(format!(
                    "{name}'s join info is for a group labelled as something else; refusing"
                )));
            }
            // A GroupInfo that reached the slot although the channel is locked (SPEC §8.1a):
            // its members would reject the join, so don't try.
            if invite_locked(group.extensions()) {
                let _ = group.delete(self.provider.storage());
                return Err(ClientError::NotPermitted(format!(
                    "{name} is invite-only: ask someone in it to /invite you"
                )));
            }
            // Everyone in the group must be the network member it claims to be (review C1).
            let mut seen: Vec<Vec<u8>> = Vec::new();
            for l in leaves(&group) {
                let bad = match self.require_bound(net, &l, "a member of the channel") {
                    Err(e) => Some(e),
                    Ok(()) if seen.contains(&l.sig) => Some(ClientError::NotPermitted(
                        "the channel has a duplicated member".into(),
                    )),
                    Ok(()) => None,
                };
                if let Some(e) = bad {
                    let _ = group.delete(self.provider.storage());
                    return Err(e);
                }
                seen.push(l.sig);
            }
            let (commit, _, _) = bundle.into_contents();
            let p = Payload::Mls(to_bytes(&commit)?);
            let lost = match t
                .append_signed(&writer, seal::seal(&epoch_seal, &epoch_mailbox, &p)?)
                .await?
            {
                AppendOutcome::Appended { seq } => {
                    if seq > 1
                        && self
                            .earlier_commit_plausible(
                                &t,
                                &epoch_mailbox,
                                &epoch_seal,
                                seq,
                                &ann.group_id,
                                epoch,
                            )
                            .await?
                    {
                        None
                    } else {
                        Some(seq)
                    }
                }
                AppendOutcome::CommitConflict { .. } => {
                    capped = true;
                    None
                }
            };
            let Some(seq) = lost else {
                let _ = group.delete(self.provider.storage());
                tokio::time::sleep(Duration::from_millis(50 * (1 << attempt))).await;
                continue;
            };
            let keys = epoch_secret(&group, &self.provider)?;
            let mut prev = MailboxCursor::new(MailboxKeys {
                mailbox: epoch_mailbox,
                seal: epoch_seal,
            });
            prev.cursor = seq;
            self.net_mut(net)?.channels.push(ChannelRec {
                name: name.clone(),
                group: GroupRec {
                    group_id: B64(group.group_id().as_slice().to_vec()),
                    cur: MailboxCursor::for_epoch(keys),
                    prev: Some(prev),
                    prev_until_ms: now_ms() + PREV_WINDOW_MS,
                    legacy: None,
                    wake: Default::default(),
                },
                closed: false,
                topic: ann.topic.clone(),
                hooks: vec![],
                hooks_announce_ms: 0,
            });
            self.dirty = true;
            let g = GroupRef::Channel(net, id);
            if let Err(e) = self.publish_join_info(&g).await {
                self.report(Some(b.clone()), &e);
            }
            if let Some(bi) = self.buffer_info(&b) {
                self.emit(Event::BufferOpened(bi));
            }
            let me = self.my_member(net)?;
            let nick = self.display_nick(net, &me);
            let count = self.group_size(&g);
            let c = local::change(ChangeKind::Joined, Some(me), &nick, None, None, count);
            self.seam(&b, "-->", format!("{nick} has joined {name}"), c);
            self.add_my_devices(&g).await;
            if !ann.topic.is_empty() {
                self.emit(Event::Topic {
                    buffer: b.clone(),
                    topic: ann.topic.clone(),
                    by: None,
                });
            }
            self.emit(Event::MembersChanged(b.clone()));
            return Ok(b);
        }
        if capped {
            // The epoch's external-commit cap is full (SPEC §8.1): its members move the
            // channel to a fresh epoch after a delay, or one of them can invite me now.
            return Err(ClientError::NotPermitted(format!(
                "{name} isn't taking joins right now: too many join attempts were made in its \
                 current state (someone on the network may be doing this on purpose). Try \
                 again in a few minutes, or ask someone in it to /invite you"
            )));
        }
        Err(ClientError::Mls(format!(
            "could not join {name}: join info stayed stale (try again)"
        )))
    }

    /// An external joiner can't decrypt the epoch's other commits, so it can't tell whether
    /// an earlier one is valid. Only holders of the epoch's keys can post there (SPEC §6.2),
    /// and the content type is in the clear: it skips what isn't a commit, rules out junk
    /// (bad seal, not MLS, wrong group or epoch) and treats any other commit as a lost race
    /// (SPEC §8.1).
    async fn earlier_commit_plausible(
        &self,
        t: &Link,
        mb: &rainshadow_proto::ids::MailboxId,
        seal_key: &rainshadow_proto::ids::SealKey,
        stop: u64,
        gid: &[u8],
        epoch: u64,
    ) -> Result<bool> {
        let mut after = 0;
        for _ in 0..MAX_PAGES {
            let page = t.fetch(mb, after, FETCH_LIMIT).await?;
            let more = page.more && !page.entries.is_empty();
            for e in page.entries {
                if e.seq >= stop {
                    return Ok(false);
                }
                after = e.seq;
                let Ok(Payload::Mls(bytes)) = seal::open(seal_key, mb, &e.sealed) else {
                    continue;
                };
                let Ok(pm) = parse_msg(&bytes)
                    .and_then(|m| m.try_into_protocol_message().map_err(mls))
                else {
                    continue;
                };
                if pm.content_type() == ContentType::Commit
                    && pm.group_id().as_slice() == gid
                    && pm.epoch().as_u64() == epoch
                {
                    return Ok(true);
                }
            }
            if !more {
                break;
            }
        }
        Ok(false)
    }

    pub async fn invite(&mut self, buffer: &BufferId, nick: &str) -> Result<()> {
        let BufferId::Channel { network: net, id: group } = buffer else {
            return Err(ClientError::Invalid("/invite works in channels".into()));
        };
        let net = *net;
        self.require_online_net(net, "/invite")?;
        let name = self
            .channel_display(net, group)
            .ok_or(ClientError::NoSuchBuffer)?;
        let target = self.member_by_nick(net, nick)?;
        if target == self.my_member(net)? {
            return Err(ClientError::Invalid("you can't invite yourself".into()));
        }
        let g = GroupRef::Channel(net, *group);
        self.sync_group(&g).await?;
        if member_ids(&self.load_gref(&g)?).contains(&target) {
            return Err(ClientError::Invalid(format!("{nick} is already in {name}")));
        }
        // One KeyPackage per device of theirs (SPEC §3.2); devices without one are brought
        // in later by their own other devices.
        let kps = self.claim_kps(net, target, None).await?;
        if kps.is_empty() {
            return Err(ClientError::NoKeyPackages);
        }
        // MLS admits only leaves that support the invite-only lock into a locked channel
        // (SPEC §8.1a): a client from before it has to update first.
        let kps = self.lock_ready_kps(&g, kps)?;
        if kps.is_empty() {
            return Err(ClientError::NotPermitted(format!(
                "{name} is locked invite-only and {nick}'s client predates the lock: they \
                 need to update before they can be invited"
            )));
        }
        let add: Vec<KeyPackage> = kps.iter().map(|c| c.kp.clone()).collect();
        let w = self
            .commit_with(&g, |grp, p, s| {
                if member_ids(grp).contains(&target) {
                    return Ok(None);
                }
                let (c, w, _) = grp.add_members(p, s, &add).map_err(mls)?;
                Ok(Some((c, Some(w))))
            })
            .await?;
        let Some(Some(welcome)) = w else {
            return Ok(());
        };
        self.deliver_welcome(net, &kps, &welcome).await?;
        self.wake_invite(&g, target);
        let who = self.display_nick(net, &target);
        self.notice(buffer, "--", format!("you invited {who} to {name}"));
        Ok(())
    }

    pub async fn open_query(&mut self, net: NetworkId, nick: &str) -> Result<BufferId> {
        let target = self.member_by_nick(net, nick)?;
        if target == self.my_member(net)? {
            return Err(ClientError::Invalid("you can't query yourself".into()));
        }
        let b = BufferId::Query {
            network: net,
            peer: target,
        };
        if self.net(net)?.queries.iter().any(|q| q.peer == target) {
            // Closed here earlier: reopen the group we still share (#52), never a new one.
            self.show_query(&b);
            return Ok(b);
        }
        self.require_online_net(net, "opening a new query")?;
        let mut kps = self.claim_kps(net, target, None).await?;
        if kps.is_empty() {
            return Err(ClientError::NoKeyPackages);
        }
        // My other devices come in with the peer, in the same commit (SPEC §3.2); any
        // without a KeyPackage to claim are left to the sweep.
        let me = self.my_member(net)?;
        let my_key = self.net(net)?.sig_pub.0.clone();
        let siblings: Vec<Vec<u8>> = self.my_device_keys(net).into_iter().filter(|k| *k != my_key).collect();
        let mut with_siblings = false;
        if !siblings.is_empty() {
            match self.claim_kps(net, me, Some(&siblings)).await {
                Ok(mine) => {
                    with_siblings = !mine.is_empty();
                    kps.extend(mine);
                }
                Err(e) => self.report(Some(b.clone()), &e),
            }
        }
        let grec = self.new_group(net, &GroupLabel::Query)?;
        self.net_mut(net)?.queries.push(QueryRec {
            peer: target,
            group: grec,
            topic: String::new(),
            created_by_me: true,
            hidden: false,
        });
        self.dirty = true;
        let g = GroupRef::Query(net, target);
        let add: Vec<KeyPackage> = kps.iter().map(|c| c.kp.clone()).collect();
        let r = self
            .commit_with(&g, |grp, p, s| {
                let (c, w, _) = grp.add_members(p, s, &add).map_err(mls)?;
                Ok(Some((c, Some(w))))
            })
            .await;
        let welcome = match r {
            Ok(Some(Some(w))) => w,
            Ok(_) => return Err(ClientError::Mls("no welcome produced".into())),
            Err(e) => {
                let _ = self.drop_group_quiet(&g);
                return Err(e);
            }
        };
        let (theirs, mine): (Vec<Claimed>, Vec<Claimed>) = kps.into_iter().partition(|c| c.member == target);
        self.deliver_welcome(net, &theirs, &welcome).await?;
        if with_siblings && let Err(e) = self.deliver_welcome(net, &mine, &welcome).await {
            self.report(Some(b.clone()), &e);
        }
        self.wake_invite(&g, target);
        if let Some(bi) = self.buffer_info(&b) {
            self.emit(Event::BufferOpened(bi));
        }
        Ok(b)
    }

    fn drop_group_quiet(&mut self, g: &GroupRef) -> Result<()> {
        let gid = self.grec(g)?.group_id.0.clone();
        if let Ok(mut grp) = self.load_group(&gid) {
            let _ = grp.delete(self.provider.storage());
        }
        match g {
            GroupRef::Channel(n, c) => self.net_mut(*n)?.channels.retain(|x| cid(x) != *c),
            GroupRef::Query(n, p) => self.net_mut(*n)?.queries.retain(|x| &x.peer != p),
            GroupRef::Devices(n) => self.net_mut(*n)?.devices = None,
            GroupRef::Network(_) => {}
        }
        self.dirty = true;
        Ok(())
    }

    /// Leave a channel on every device of mine (SPEC §3.2), or close a query here.
    pub async fn part(&mut self, buffer: &BufferId, reason: Option<&str>) -> Result<()> {
        let g = GroupRef::from_buffer(buffer)?;
        if let GroupRef::Channel(net, _) = &g {
            self.require_online_net(*net, "/part")?;
            let gid = self.grec(&g)?.group_id.0.clone();
            self.note_parted(*net, &gid);
            // First, so my other devices don't bring this one back in meanwhile.
            let body = AppBody::Parted(rainshadow_proto::app::SyncBuffer::Channel(gid));
            if let Err(e) = self.send_devices(*net, body).await {
                self.report(Some(BufferId::Network(*net)), &e);
            }
        }
        self.part_here(buffer, reason, true).await
    }

    /// Leave a channel (or close a query) on this device only. `announce` sends the channel a
    /// `Part` first, so everyone sees "{nick} has left" with the reason right away: that's
    /// for me leaving, not for one of my devices going while the others stay (SPEC §3.2),
    /// which no one else should notice (my member stays in the group through them).
    pub(super) async fn part_here(&mut self, buffer: &BufferId, reason: Option<&str>, announce: bool) -> Result<()> {
        let g = GroupRef::from_buffer(buffer)?;
        match &g {
            GroupRef::Network(_) | GroupRef::Devices(_) => Err(ClientError::Invalid(
                "leaving a whole network is not supported in the POC".into(),
            )),
            GroupRef::Query(n, p) => {
                // Closing a query only hides it here (SPEC §8.3, #52). The group stays, and
                // with it my place in the conversation: the peer's next message reaches me
                // and shows the buffer again, and my next /query reuses it. Dropping the
                // group instead left the peer writing into a group I no longer held.
                let (n, p) = (*n, *p);
                let q = self
                    .net(n)?
                    .queries
                    .iter()
                    .find(|q| q.peer == p)
                    .ok_or(ClientError::NoSuchBuffer)?;
                if q.hidden {
                    return Err(ClientError::NoSuchBuffer);
                }
                // What's there now counts as seen, so a reopen shows only what's new.
                self.mark_read(buffer);
                if let Some(q) = self.net_mut(n)?.queries.iter_mut().find(|q| q.peer == p) {
                    q.hidden = true;
                }
                self.dirty = true;
                self.emit(Event::BufferClosed(buffer.clone()));
                Ok(())
            }
            GroupRef::Channel(net, _) => {
                let net = *net;
                self.grec(&g)?;
                let name = self.where_name(&g);
                // Best effort: tell the channel why, then propose our own removal.
                if announce {
                    let _ = self
                        .send_app(
                            &g,
                            AppBody::Part {
                                reason: reason
                                    .filter(|r| r.len() <= names::MAX_REASON_LEN)
                                    .map(str::to_string),
                            },
                        )
                        .await;
                }
                let t = self.transport_for_net(net)?;
                let signer = self.signer(net)?;
                let rec = self.grec(&g)?.clone();
                let mut group = self.load_group(&rec.group_id.0)?;
                if group.members().count() > 1 {
                    let prop = group.leave_group(&self.provider, &signer).map_err(mls)?;
                    let sealed = seal::seal(
                        &rec.cur.seal,
                        &rec.cur.mailbox,
                        &Payload::Mls(to_bytes(&prop)?),
                    )?;
                    t.append_epoch(&rec.cur, sealed).await?;
                }
                self.drop_group_quiet(&g)?;
                let me = self.my_member(net)?;
                let nick = self.display_nick(net, &me);
                let why = reason.map(str::to_string).filter(|r| !r.is_empty());
                let c = local::change(ChangeKind::Left, Some(me), &nick, None, why, None);
                self.seam(buffer, "<--", format!("you have left {name}"), c);
                self.emit(Event::BufferClosed(buffer.clone()));
                Ok(())
            }
        }
    }

    /// A listed channel I'm in whose entry I may change (creator or network op), checked
    /// against a fresh directory. Returns its network and directory entry.
    async fn manageable(
        &mut self,
        buffer: &BufferId,
        what: &str,
    ) -> Result<(NetworkId, ChannelAnnouncement)> {
        let BufferId::Channel { network: net, id: group } = buffer else {
            return Err(ClientError::Invalid(format!("{what} works in channels")));
        };
        let net = *net;
        let ch = self.channel(net, group).cloned().ok_or(ClientError::NoSuchBuffer)?;
        let name = self.channel_display(net, group).unwrap_or_else(|| ch.name.clone());
        if ch.closed {
            return Err(ClientError::NotPermitted(format!(
                "{name} is secret (not listed): secret channels can't be renamed, regrouped \
                 or opened yet"
            )));
        }
        self.require_online_net(net, what)?;
        self.sync_group(&GroupRef::Network(net)).await?;
        let entry = self
            .dir_entry(net, &ch.group.group_id.0)
            .cloned()
            .ok_or_else(|| ClientError::Invalid(format!("{name} isn't in the directory")))?;
        let n = self.net(net)?;
        if entry.created_by != n.my_member && !n.ops.contains(&n.my_member) {
            return Err(ClientError::NotPermitted(format!(
                "only {name}'s creator or a network op can {what}"
            )));
        }
        Ok((net, entry))
    }

    /// Send a `ChannelUpdate` and apply it locally (own network messages aren't read back).
    async fn send_channel_update(&mut self, net: NetworkId, u: ChannelUpdate) -> Result<()> {
        let me = self.my_member(net)?;
        let ng = GroupRef::Network(net);
        let body = AppBody::ChannelUpdate(u);
        let (id, msg) = self.send_app(&ng, body.clone()).await?;
        self.apply_body(&ng, me, id, msg.ts_ms, body, true);
        Ok(())
    }

    pub async fn rename_channel(&mut self, buffer: &BufferId, new_name: &str) -> Result<BufferId> {
        let new_name = names::normalize_channel(new_name);
        names::validate_channel(&new_name)?;
        let (net, entry) = self.manageable(buffer, "rename it").await?;
        if entry.name == new_name {
            return Err(ClientError::Invalid(format!("it is already called {new_name}")));
        }
        if self.net(net)?.directory.iter().any(|d| d.name == new_name) {
            return Err(ClientError::Invalid(format!("{new_name} is already listed")));
        }
        // Closed channels of mine with that name don't matter: they show their tags
        // (SPEC §8.2a). Another open one would (one an op retired from the directory).
        if self.open_channel_named(net, &new_name).is_some() {
            return Err(ClientError::Invalid(format!(
                "you're in another open channel named {new_name}; pick another name"
            )));
        }
        let u = ChannelUpdate {
            group_id: entry.group_id,
            name: Some(new_name),
            invite_only: None,
            group: None,
        };
        self.send_channel_update(net, u).await?;
        // Same buffer: a channel is its group, the name is only what it shows.
        Ok(buffer.clone())
    }

    pub async fn set_channel_invite_only(&mut self, buffer: &BufferId, invite_only: bool) -> Result<()> {
        let what = if invite_only { "make it invite-only" } else { "open it" };
        let (net, entry) = self.manageable(buffer, what).await?;
        let g = GroupRef::from_buffer(buffer)?;
        self.sync_group(&g).await?;
        let listed_same = self.dir_meta(net, &entry.group_id).invite_only == invite_only;
        let locked = invite_locked(self.load_gref(&g)?.extensions());
        if listed_same && locked == invite_only {
            let is = if invite_only { "invite-only" } else { "open" };
            self.notice(buffer, "--", format!("{} is already {is}", entry.name));
            return Ok(());
        }
        // The directory first: whoever merges the lock commit below has read the network
        // log after it (SPEC §8.5), so it has this update too.
        if !listed_same {
            let u = ChannelUpdate {
                group_id: entry.group_id,
                name: None,
                invite_only: Some(invite_only),
                group: None,
            };
            self.send_channel_update(net, u).await?;
        }
        if invite_only {
            // The lock, in the group itself (SPEC §8.1a). Its commit also moves the group
            // on, so the GroupInfo left in the join slot is for a dead epoch.
            let behind = self.set_lock(&g, true).await?;
            if !behind.is_empty() {
                // Some leaf can't carry the lock yet (`set_lock` moved the group on all the
                // same); it follows once their clients have refreshed (`invite_only_upkeep`).
                let names: Vec<String> = behind.iter().map(|m| self.display_nick(net, m)).collect();
                self.notice(
                    buffer,
                    "--",
                    format!(
                        "{} is invite-only, but not locked yet: the clients of {} don't support \
                         the lock, so a commit of theirs can still reopen it to self-joins. It \
                         locks once they update.",
                        entry.name,
                        names.join(", ")
                    ),
                );
            }
        } else {
            self.set_lock(&g, false).await?;
            self.publish_join_info(&g).await?;
        }
        Ok(())
    }

    pub async fn set_channel_group(&mut self, buffer: &BufferId, group: Option<&str>) -> Result<()> {
        let group = group.map(str::trim).unwrap_or_default().to_string();
        if !group.is_empty() {
            names::validate_channel_group(&group)?;
        }
        let (net, entry) = self.manageable(buffer, "change its group").await?;
        if self.dir_meta(net, &entry.group_id).group == group {
            return Ok(());
        }
        let u = ChannelUpdate {
            group_id: entry.group_id,
            name: None,
            invite_only: None,
            group: Some(group),
        };
        self.send_channel_update(net, u).await
    }

    pub async fn set_topic(&mut self, buffer: &BufferId, topic: &str) -> Result<()> {
        let g = GroupRef::from_buffer(buffer)?;
        if let GroupRef::Network(_) = g {
            return Err(ClientError::Invalid("networks have no topic".into()));
        }
        if topic.len() > names::MAX_TOPIC_LEN {
            return Err(ClientError::Invalid("topic too long".into()));
        }
        let body = AppBody::Topic {
            topic: topic.to_string(),
        };
        let (id, msg, _) = self.post_app(&g, body.clone()).await?;
        let me = self.my_member(g.net())?;
        self.apply_body(&g, me, id, msg.ts_ms, body, true);
        // Open channels carry their topic in the network directory so later joiners (who
        // can't read pre-join channel messages) learn it. Only the creator may update the
        // directory entry (see apply_network_body), so others' topics stay channel-local.
        // Only for the directory entry of this very group: a closed channel's topic must
        // never reach the network group, even if an open channel shares its name.
        if let GroupRef::Channel(net, id) = &g
            && let Some(ch) = self.channel(*net, id).filter(|c| !c.closed)
        {
            let gid = ch.group.group_id.0.clone();
            let entry = self
                .net(*net)?
                .directory
                .iter()
                .find(|c| c.created_by == me && c.group_id == gid)
                .cloned();
            if let Some(mut ann) = entry {
                ann.topic = topic.to_string();
                let ng = GroupRef::Network(*net);
                let body = AppBody::ChannelAnnounce(ann);
                let (id, msg, _) = self.post_app(&ng, body.clone()).await?;
                self.apply_body(&ng, me, id, msg.ts_ms, body, true);
            }
        }
        Ok(())
    }

    pub async fn send(
        &mut self,
        buffer: &BufferId,
        text: &str,
        reply_to: Option<MsgId>,
        action: bool,
    ) -> Result<MsgId> {
        let g = GroupRef::from_buffer(buffer)?;
        if text.is_empty() {
            return Err(ClientError::Invalid("empty message".into()));
        }
        if text.len() > names::MAX_TEXT_LEN {
            return Err(ClientError::Invalid(format!(
                "message too long (max {} bytes)",
                names::MAX_TEXT_LEN
            )));
        }
        let body = if action {
            AppBody::Action {
                text: text.to_string(),
                reply_to,
            }
        } else {
            AppBody::Privmsg {
                text: text.to_string(),
                reply_to,
            }
        };
        let (id, msg, queued) = self.post_app(&g, body.clone()).await?;
        let me = self.my_member(g.net())?;
        if queued {
            self.queue_mark.insert(id);
        }
        self.apply_body(&g, me, id, msg.ts_ms, body, true);
        self.queue_mark.remove(&id);
        Ok(id)
    }

    pub async fn edit(&mut self, buffer: &BufferId, target: MsgId, text: &str) -> Result<()> {
        let g = GroupRef::from_buffer(buffer)?;
        self.ensure_hist(buffer);
        let ok = self.hist[buffer]
            .lines
            .iter()
            .any(|l| l.id == Some(target) && l.mine && l.kind != Kind::Notice);
        if !ok {
            return Err(ClientError::NotPermitted("you can only edit your own messages".into()));
        }
        if text.is_empty() || text.len() > names::MAX_TEXT_LEN {
            return Err(ClientError::Invalid("edit text is empty or too long".into()));
        }
        let body = AppBody::Edit {
            target,
            text: text.to_string(),
        };
        let (id, msg, _) = self.post_app(&g, body.clone()).await?;
        let me = self.my_member(g.net())?;
        self.apply_body(&g, me, id, msg.ts_ms, body, true);
        Ok(())
    }

    pub async fn react(
        &mut self,
        buffer: &BufferId,
        target: MsgId,
        emoji: &str,
        remove: bool,
    ) -> Result<()> {
        let g = GroupRef::from_buffer(buffer)?;
        self.ensure_hist(buffer);
        if !self.hist[buffer].lines.iter().any(|l| l.id == Some(target)) {
            return Err(ClientError::NoSuchMsgId(target.to_hex()[..6].to_string()));
        }
        if emoji.is_empty() || emoji.len() > names::MAX_REACTION_LEN {
            return Err(ClientError::Invalid("reaction is empty or too long".into()));
        }
        let body = AppBody::Reaction {
            target,
            emoji: emoji.to_string(),
            remove,
        };
        let (id, msg, _) = self.post_app(&g, body.clone()).await?;
        let me = self.my_member(g.net())?;
        self.apply_body(&g, me, id, msg.ts_ms, body, true);
        Ok(())
    }

    // ----- local queries -----

    fn buffer_info(&mut self, b: &BufferId) -> Option<BufferInfo> {
        self.ensure_hist(b);
        let (unread, mentions, for_you, last_activity_ms) = self
            .hist
            .get(b)
            .map(|h| (h.unread, h.mentions, h.for_you, h.lines.last().map(|l| l.ts_ms).unwrap_or(0)))
            .unwrap_or((0, 0, 0, 0));
        let mut meta = ChannelMeta::default();
        let (section, sort) = match b {
            BufferId::Channel { network, id } => self.channel_place(*network, *id),
            _ => (None, 0),
        };
        let (title, topic, closed) = match b {
            BufferId::Status => ("status".to_string(), None, false),
            BufferId::Network(n) => (self.net(*n).ok()?.name.clone(), None, false),
            BufferId::Channel { network, id: group } => {
                let c = self.channel(*network, group)?;
                if !c.closed && self.dir_entry(*network, &c.group.group_id.0).is_some() {
                    meta = self.dir_meta(*network, &c.group.group_id.0);
                }
                (
                    self.channel_display(*network, group)?,
                    Some(c.topic.clone()).filter(|t| !t.is_empty()),
                    c.closed,
                )
            }
            BufferId::Query { network, peer } => {
                let q = self
                    .net(*network)
                    .ok()?
                    .queries
                    .iter()
                    .find(|q| q.peer == *peer && !q.hidden)?;
                (
                    self.display_nick(*network, peer),
                    Some(q.topic.clone()).filter(|t| !t.is_empty()),
                    false,
                )
            }
        };
        Some(BufferInfo {
            id: b.clone(),
            title,
            topic,
            unread,
            closed,
            invite_only: meta.invite_only,
            group: Some(meta.group).filter(|g| !g.is_empty()),
            section,
            sort,
            mentions,
            last_activity_ms,
            for_you,
            notify: self.notify_level(b),
            read: self.read_position(b),
        })
    }

    pub fn buffers(&mut self) -> Vec<BufferInfo> {
        let mut ids = vec![BufferId::Status];
        for id in self.network_order() {
            let Ok(n) = self.net(id) else { continue };
            if n.joined_via_invite && !n.bootstrapped {
                continue;
            }
            ids.push(BufferId::Network(id));
            for (_, cs) in self.channel_sections(id) {
                for c in cs {
                    ids.push(BufferId::Channel {
                        network: id,
                        id: c,
                    });
                }
            }
            let Ok(n) = self.net(id) else { continue };
            for q in &n.queries {
                ids.push(BufferId::Query {
                    network: id,
                    peer: q.peer,
                });
            }
        }
        ids.iter().filter_map(|b| self.buffer_info(b)).collect()
    }

    fn to_member(&self, net: NetworkId, m: &openmls::prelude::Member) -> Option<Member> {
        let id = member_id_of(&m.credential)?;
        let n = self.net(net).ok()?;
        let nick = Self::display_nick_in(n, &id);
        // One identity, one fingerprint over all of its device keys (SPEC §3.2); with one
        // device it is that key's fingerprint, as before.
        let mut keys = self.device_keys_of(net, &id);
        if keys.is_empty() {
            keys.push(m.signature_key.clone());
        }
        let fingerprint = kdf::identity_fingerprint(&keys);
        let devices = keys.iter().map(|k| kdf::fingerprint(k)).collect();
        let is_me = id == n.my_member;
        let compared = if is_me {
            crate::api::Compared::Never
        } else {
            self.compared_state(net, &id, &fingerprint, &self.claimed_nick(net, &id))
        };
        let bot = n.bots.iter().find(|(m, _)| *m == id).map(|(_, a)| a.clone());
        let avatar = self.avatar_of(net, &id);
        Some(Member { id, op: n.ops.contains(&id), nick, fingerprint, devices, is_me, compared, bot, avatar })
    }

    /// SPEC §8.13: a bot says so on each network, and again after each newcomer joins (it
    /// can't read what was said before its Welcome). Never on a timer: a scheduled append
    /// would mark the bot to the server. Members who missed it learn from its activity
    /// lines ([`Engine::learn_bot`]).
    async fn announce_bot(&mut self, net: NetworkId) -> Result<()> {
        let Some(about) = self.cfg.bot.clone() else { return Ok(()) };
        let n = self.net(net)?;
        if n.bot_announced || n.network_secret.is_none() {
            return Ok(());
        }
        let about: String = names::strip_unsafe(&about);
        let mut cut = about.len().min(rainshadow_proto::app::MAX_BOT_ABOUT);
        while !about.is_char_boundary(cut) {
            cut -= 1;
        }
        let about = about[..cut].to_string();
        self.send_app(&GroupRef::Network(net), AppBody::Bot { about: about.clone() }).await?;
        let me = self.my_member(net)?;
        let n = self.net_mut(net)?;
        n.bots.retain(|(m, _)| *m != me);
        n.bots.push((me, about));
        n.bot_announced = true;
        self.dirty = true;
        Ok(())
    }

    /// `sender` says it is a bot (SPEC §8.13): its `Bot` announcement (`about`), or, when I
    /// missed that, any activity line of its (`about` None: keeps what I know, else ""). A
    /// self-claim either way; members are told once, in the network buffer.
    pub(crate) fn learn_bot(&mut self, net: NetworkId, sender: MemberId, about: Option<String>) {
        let Ok(me) = self.my_member(net) else { return };
        let Ok(n) = self.net_mut(net) else { return };
        let known = n.bots.iter().any(|(m, _)| *m == sender);
        if known && about.is_none() {
            return;
        }
        n.bots.retain(|(m, _)| *m != sender);
        n.bots.push((sender, about.unwrap_or_default()));
        self.dirty = true;
        if !known && sender != me {
            let nick = self.display_nick(net, &sender);
            self.notice(
                &BufferId::Network(net),
                "--",
                format!("{nick} is a bot: whoever runs it can read every channel it is in"),
            );
        }
        self.members_changed_all(net);
    }

    /// " (bot)" after a member's nick in join notices, if they said they are one.
    fn bot_suffix(&self, net: NetworkId, m: &MemberId) -> &'static str {
        match self.net(net) {
            Ok(n) if n.bots.iter().any(|(b, _)| b == m) => " (bot)",
            _ => "",
        }
    }

    pub fn names(&self, buffer: &BufferId) -> Result<Vec<Member>> {
        let g = GroupRef::from_buffer(buffer)?;
        let group = self.load_gref(&g)?;
        let net = g.net();
        let mut out: Vec<Member> = Vec::new();
        for m in group.members().filter_map(|m| self.to_member(net, &m)) {
            if !out.iter().any(|o| o.id == m.id) {
                out.push(m);
            }
        }
        out.sort_by(|a, b| {
            b.op.cmp(&a.op)
                .then_with(|| a.nick.to_ascii_lowercase().cmp(&b.nick.to_ascii_lowercase()))
        });
        Ok(out)
    }

    pub fn whois(&self, net: NetworkId, nick: &str) -> Result<Member> {
        let target = self.member_by_nick(net, nick)?;
        let group = self.load_gref(&GroupRef::Network(net))?;
        group
            .members()
            .filter_map(|m| self.to_member(net, &m))
            .find(|m| m.id == target)
            .ok_or_else(|| ClientError::NoSuchNick(nick.to_string()))
    }

    pub fn history(&mut self, buffer: &BufferId, limit: usize) -> Result<Vec<ChatLine>> {
        self.ensure_hist(buffer);
        let h = &self.hist[buffer];
        let counts = Self::reply_counts(&h.lines);
        let mut out: Vec<ChatLine> = h
            .lines
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, l)| !l.state.is_discarded())
            .take(limit)
            .map(|(i, l)| self.render(buffer, i, l, &counts))
            .collect();
        out.reverse();
        self.tag_for_you(buffer, &mut out);
        Ok(out)
    }

    pub fn thread(&mut self, buffer: &BufferId, root: MsgId) -> Result<Vec<ChatLine>> {
        self.ensure_hist(buffer);
        let h = &self.hist[buffer];
        let parent: HashMap<MsgId, Option<MsgId>> = h
            .lines
            .iter()
            .filter_map(|l| l.id.map(|id| (id, l.reply_to)))
            .collect();
        if !parent.contains_key(&root) {
            return Err(ClientError::NoSuchMsgId(root.to_hex()[..6].to_string()));
        }
        let in_thread = |l: &StoredLine| -> bool {
            if l.id == Some(root) {
                return true;
            }
            let mut cur = l.reply_to;
            let mut depth = 0;
            while let Some(p) = cur {
                if p == root {
                    return true;
                }
                depth += 1;
                if depth > 64 {
                    return false;
                }
                cur = parent.get(&p).copied().flatten();
            }
            false
        };
        let counts = Self::reply_counts(&h.lines);
        let mut out: Vec<ChatLine> = h
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| in_thread(l) && !l.state.is_discarded())
            .map(|(i, l)| self.render(buffer, i, l, &counts))
            .collect();
        self.tag_for_you(buffer, &mut out);
        Ok(out)
    }

    pub fn resolve_msgid(&mut self, buffer: &BufferId, prefix: &str) -> Result<MsgId> {
        let prefix = prefix.trim().to_ascii_lowercase();
        if prefix.len() < 4 || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ClientError::Invalid(
                "message id prefix must be at least 4 hex characters".into(),
            ));
        }
        self.ensure_hist(buffer);
        let mut hits: Vec<MsgId> = self.hist[buffer]
            .lines
            .iter()
            .filter(|l| !l.state.is_discarded())
            .filter_map(|l| l.id)
            .filter(|id| id.matches_prefix(&prefix))
            .collect();
        hits.sort();
        hits.dedup();
        match hits.as_slice() {
            [] => Err(ClientError::NoSuchMsgId(prefix)),
            [one] => Ok(*one),
            _ => Err(ClientError::AmbiguousMsgId(prefix)),
        }
    }
}

#[path = "usability.rs"]
pub(crate) mod usability;

#[path = "local.rs"]
pub(crate) mod local;

#[path = "rotation.rs"]
pub(crate) mod rotation;

#[path = "invite_only.rs"]
mod invite_only;
#[path = "kpstores.rs"]
pub(crate) mod kpstores;
use kpstores::{Claimed, InboxRef};
#[path = "joinheal.rs"]
mod joinheal;
#[path = "hooks.rs"]
mod hooks;
#[path = "gossip.rs"]
mod gossip;
#[path = "avatar.rs"]
pub(crate) mod avatar;
#[path = "activity.rs"]
pub(crate) mod activity;

#[cfg(test)]
impl Engine {
    /// An open channel's join slot keys at the network's current generation.
    pub(crate) fn t_join_keys(&self, net: NetworkId, gid: &[u8]) -> MailboxKeys {
        let ns = self.net(net).unwrap().network_secret.as_ref().unwrap();
        kdf::join_keys(&kdf::channel_join_secret(ns, gid))
    }

    /// The serialized `MLSMessage(GroupInfo)` I would publish for the group `gid` (with its
    /// ratchet tree), and the signer that signed it.
    pub(crate) fn t_group_info(&self, net: NetworkId, gid: &[u8]) -> (Vec<u8>, SignatureKeyPair) {
        let signer = self.signer(net).unwrap();
        let group = self.load_group(gid).unwrap();
        let gi = group
            .export_group_info(self.provider.crypto(), &signer, true)
            .unwrap();
        (to_bytes(&gi).unwrap(), signer)
    }

    /// What a member of `g` publishes in its join slot, with `group_info`.
    pub(crate) fn t_join_payload(&self, g: &MlsGroup, group_info: Vec<u8>) -> Payload {
        let ek = epoch_keys_full(g, &self.provider).unwrap();
        Payload::EpochJoinInfo {
            group_info,
            epoch: g.epoch().as_u64(),
            member_key: ek.member_pub(),
            join_key: ek.join.clone(),
            epoch_seal: ek.keys.seal.clone(),
        }
    }

    /// Put `group_info` in the join slot of the open channel `gid`, as its members do.
    pub(crate) async fn t_put_join_info(&mut self, net: NetworkId, gid: &[u8], group_info: Vec<u8>) {
        let g = self.load_group(gid).unwrap();
        let p = self.t_join_payload(&g, group_info);
        let k = self.t_join_keys(net, gid);
        let t = self.transport_for_net(net).unwrap();
        t.put_slot(&k.mailbox, seal::seal(&k.seal, &k.mailbox, &p).unwrap())
            .await
            .unwrap();
    }
}

#[path = "outbox.rs"]
pub(crate) mod outbox;

#[path = "encryption.rs"]
pub(crate) mod encryption;

#[path = "files.rs"]
pub(crate) mod files;

#[path = "wake.rs"]
pub(crate) mod wake;

#[path = "devices.rs"]
pub(crate) mod devices;

#[path = "account.rs"]
mod account;
#[path = "recovery.rs"]
mod recovery;
#[path = "devsync.rs"]
pub(crate) mod devsync;

// my sidebar layout (SPEC §8.10)
#[path = "layout.rs"]
pub(crate) mod layout;

#[cfg(test)]
#[path = "adversarial_tests.rs"]
mod adversarial_tests;
