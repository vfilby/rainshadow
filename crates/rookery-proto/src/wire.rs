//! What lives inside a sealed envelope (SPEC.md §5). Encoded with postcard.
//!
//! Which variants may appear where:
//!
//! | Mailbox / slot                        | Variants                                   |
//! |---------------------------------------|--------------------------------------------|
//! | epoch message mailbox (append)        | `Mls` (PrivateMessage, or external-commit PublicMessage) |
//! | channel join slot (slot)              | `JoinInfo`                                 |
//! | invite mailbox (append)               | `JoinRequest` (joiner), `JoinAccept` (inviter) |
//! | member KeyPackage store (kp deposit)  | `KeyPackage`                               |
//! | member Welcome inbox (append)         | `GroupWelcome`                             |

use serde::{Deserialize, Serialize};

use crate::ids::{MailboxId, SealKey};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Payload {
    /// TLS-serialized `MLSMessage` (PrivateMessage for app messages and member commits;
    /// PublicMessage only for external commits).
    Mls(Vec<u8>),

    /// Contents of an open channel's join slot: everything a *network member* needs to
    /// join the channel by MLS external commit without anyone being online.
    /// Republished (slot overwrite) by whoever authors each commit to the channel.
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
    },

    /// One TLS-serialized `MLSMessage(KeyPackage)`, deposited in a member's KP store.
    KeyPackage(Vec<u8>),

    /// Delivered to a member's Welcome inbox when they are added to a channel or query.
    GroupWelcome {
        /// TLS-serialized `MLSMessage(Welcome)`.
        welcome: Vec<u8>,
        kind: GroupKind,
    },
}

/// What kind of MLS group a Welcome is for. Every group except the network itself
/// lives *inside* a network (nicks, ops, KP stores come from the network).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupKind {
    Network,
    Channel { name: String, invite_only: bool },
    Query,
}
