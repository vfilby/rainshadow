//! What lives inside a sealed envelope (SPEC.md §5). Encoded with postcard.
//!
//! Which variants may appear where:
//!
//! | Mailbox / slot                        | Variants                                   |
//! |---------------------------------------|--------------------------------------------|
//! | epoch message mailbox (append)        | `Mls` (PrivateMessage, or external-commit PublicMessage) |
//! | channel join slot (slot)              | `EpochJoinInfo` (`JoinInfo` from older releases) |
//! | invite mailbox (append)               | `JoinRequest` (joiner), `JoinAccept` (inviter) |
//! | recovery link mailbox (append)        | `RecoveryOffer` (issuer), `RecoveryRequest` (recovering device), `JoinAccept` (issuer) |
//! | device KeyPackage store (kp deposit)  | `OwnedKeyPackage` (`KeyPackage` in stores from before owner-bound ones) |
//! | Welcome inbox (append)                | `GroupWelcome`                             |
//! | file chunk slot (slot)                | `FileChunk`                                |

use serde::{Deserialize, Serialize};

use crate::ids::{MailboxId, SealKey, Secret32, ServerNetId};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Payload {
    /// TLS-serialized `MLSMessage` (PrivateMessage for app messages and member commits;
    /// PublicMessage only for external commits).
    Mls(Vec<u8>),

    /// Contents of an open channel's join slot before signed epoch mailboxes: everything a
    /// *network member* needed to join the channel by MLS external commit without anyone
    /// being online. Read only, to tell a joiner that the slot predates its release;
    /// clients now publish [`Payload::EpochJoinInfo`].
    JoinInfo {
        /// TLS-serialized `MLSMessage(GroupInfo)` with the ratchet_tree extension.
        group_info: Vec<u8>,
        /// MLS epoch the GroupInfo describes.
        epoch: u64,
        /// Mailbox + seal key of that epoch, so the external commit can be posted
        /// (with commit=true) to the same mailbox all other commits for this epoch race on.
        epoch_mailbox: MailboxId,
        epoch_seal: SealKey,
    },

    /// Joiner -> inviter, in the invite mailbox.
    JoinRequest {
        /// TLS-serialized `MLSMessage(KeyPackage)` of the joiner's new network identity.
        key_package: Vec<u8>,
        /// Requested nick (informational; the joiner sends a `Nick` app message after joining).
        nick: String,
    },

    /// Inviter -> joiner, in the invite mailbox.
    JoinAccept {
        /// TLS-serialized `MLSMessage(Welcome)` for the network group.
        welcome: Vec<u8>,
        /// The network's server ID, so the joiner can read its scope before the snapshot
        /// (with the write key) arrives. Not secret: useless without the key.
        network: ServerNetId,
    },

    /// One TLS-serialized `MLSMessage(KeyPackage)`, deposited in a member's KP store.
    KeyPackage(Vec<u8>),

    /// Delivered to a member's Welcome inbox when they are added to a channel or query.
    /// Since protocol v2 the Welcome is all there is: what the group *is* (channel name,
    /// open or closed, query) travels inside MLS as the [`crate::label::GroupLabel`]
    /// GroupContext extension, encrypted to the invitee's KeyPackage. Whoever holds the
    /// network secret (and can open this envelope) learns none of it (SPEC §8.2, review M1).
    GroupWelcome {
        /// TLS-serialized `MLSMessage(Welcome)`.
        welcome: Vec<u8>,
    },

    // ---- appended later: new variants must only ever be appended ----
    /// One chunk of a shared file, in the slot [`crate::files::chunk_keys`] names (SPEC §8.8).
    FileChunk(Vec<u8>),

    /// Issuer -> recovering device, in a recovery link's mailbox, posted when the link is
    /// made (SPEC §3.3): the member's current binding, whose sealed network key the
    /// recovery key opens. Not secret: only the matching account key can use it.
    RecoveryOffer {
        binding: crate::recovery::RecoveryBinding,
    },
    /// Recovering device -> issuer, in a recovery link's mailbox: a KeyPackage under the
    /// member's ID plus the recovery-signed permission to admit it and drop every other
    /// device of theirs.
    RecoveryRequest {
        key_package: Vec<u8>,
        auth: crate::recovery::RecoveryAuth,
        nick: String,
    },
    /// Linking device -> new device, in a device link's mailbox (SPEC §3.2): a fresh nonce
    /// for the request whose KeyPackage has signature key `key`. Both devices derive the
    /// confirmation code from it ([`crate::invite::device_link_code`]). Not authenticated:
    /// a forged one only makes the codes differ, and nobody is admitted.
    LinkChallenge { key: Vec<u8>, nonce: [u8; 32] },

    /// What an open channel's join slot holds since signed epoch mailboxes (SPEC §8.1),
    /// replacing [`Payload::JoinInfo`]: the joiner also needs the epoch's join key to sign
    /// its external commit, and the member key's public half to name the mailbox
    /// (`epoch::mailbox_id(member_key, public key of join_key)`).
    EpochJoinInfo {
        /// TLS-serialized `MLSMessage(GroupInfo)` with the ratchet_tree extension.
        group_info: Vec<u8>,
        /// MLS epoch the GroupInfo describes.
        epoch: u64,
        /// The epoch's public member key.
        member_key: [u8; 32],
        /// Seed of the epoch's join key.
        join_key: Secret32,
        epoch_seal: SealKey,
    },

    /// A KeyPackage in an owner-bound store (`crate::kpstore`, SPEC §4), with the secret of
    /// the Welcome inbox its owner reads for it ([`crate::kdf::inbox_keys`]): whoever claims
    /// it posts the Welcome there. Other members don't learn the inbox unless they claim a
    /// KeyPackage that names it (issue #3).
    OwnedKeyPackage { key_package: Vec<u8>, inbox: Secret32 },
}
