//! The group label (SPEC §8.2): what a channel or query MLS group *is*. Set once by the
//! group's creator as a GroupContext extension and never changed (GroupContextExtensions
//! proposals are rejected, SPEC §8.4a), so every member agrees on it. It travels only inside
//! MLS: encrypted in Welcomes (readable only with the invitee's KeyPackage private key), and
//! in the GroupInfo an open channel publishes to its join slot (open channels are
//! network-public anyway).
//!
//! Every leaf of every rainshadow group advertises [`EXTENSION_TYPE`] in its capabilities:
//! MLS requires each member to support every GroupContext extension.
//!
//! The one GroupContext extension that does change is the invite-only lock of a listed
//! channel ([`INVITE_ONLY_EXTENSION_TYPE`], SPEC §8.1a); the label stays byte-identical.

use serde::{Deserialize, Serialize};

use crate::{ProtoError, Result};

/// GroupContext extension type carrying a postcard-encoded [`GroupLabel`]. From the
/// private-use range (RFC 9420 §17.3: 0xF000–0xFFFF).
pub const EXTENSION_TYPE: u16 = 0xF2C5;

/// Advertised in the capabilities of every leaf a client makes that handles several
/// devices per member (SPEC §3.2). Never used as an actual extension: it is a flag in the
/// KeyPackage, so an inviter can tell a joiner's client from before devices apart from a
/// current one before it adds them (SPEC §7.2). Private-use range, next to the label.
pub const DEVICES_EXTENSION_TYPE: u16 = 0xF2C6;

/// The invite-only lock of a listed channel (SPEC §8.1a): a GroupContext extension with an
/// empty body. While a channel group carries it, members reject every external commit, so
/// a GroupInfo that reaches the join slot anyway can't be used to self-join. The channel's
/// creator or a network op adds and removes it with GroupContextExtensions commits, so it
/// is ordered with the channel's own commits. Every leaf a current client makes advertises
/// the type; MLS lets a group carry it only while every leaf does, which keeps clients that
/// don't know it out of locked channels instead of forking them.
pub const INVITE_ONLY_EXTENSION_TYPE: u16 = 0xF2C7;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupLabel {
    /// A channel. Closed channels are never announced in the network directory; members
    /// invite others. Open channels are in the directory and self-joinable.
    Channel { name: String, closed: bool },
    /// A query (DM): exactly two members (each with any number of devices).
    Query,
    /// One member's own devices (SPEC §3.2): read positions and history travel here.
    /// Appended after v3: only clients that link devices ever see it.
    Devices,
}

impl GroupLabel {
    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("GroupLabel encoding is infallible")
    }

    /// Strict: trailing bytes are an error, so a label has exactly one encoding.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        match postcard::take_from_bytes::<Self>(bytes) {
            Ok((l, [])) => Ok(l),
            Ok(_) => Err(ProtoError::Encoding(
                "trailing bytes after group label".into(),
            )),
            Err(e) => Err(ProtoError::Encoding(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_strict() {
        for l in [
            GroupLabel::Channel {
                name: "#offshore".into(),
                closed: true,
            },
            GroupLabel::Channel {
                name: "#general".into(),
                closed: false,
            },
            GroupLabel::Query,
            GroupLabel::Devices,
        ] {
            let b = l.encode();
            assert_eq!(GroupLabel::decode(&b).unwrap(), l);
            let mut long = b.clone();
            long.push(0);
            assert!(GroupLabel::decode(&long).is_err());
        }
        assert!(GroupLabel::decode(&[]).is_err());
        assert!(GroupLabel::decode(&[9]).is_err());
    }
}
