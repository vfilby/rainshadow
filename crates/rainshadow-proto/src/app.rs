//! Application messages (SPEC.md §8): the plaintext of MLS application messages.
//! Encoded with postcard; message ID = [`crate::kdf::msg_id`] over the encoded bytes.
//!
//! Sender identity is *not* in here: receivers take it from the MLS sender's credential
//! (the [`MemberId`] in the BasicCredential), which MLS authenticates.

use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::ids::{MemberId, MsgId, Secret32};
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
}

/// Directory entry for an open channel. Only open channels are announced; closed channels
/// never appear in the directory, nor anywhere else in the network group (SPEC §8.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelAnnouncement {
    /// Includes the leading `#`.
    pub name: String,
    pub topic: String,
    /// Root of the channel's join slot (see [`crate::kdf::join_keys`]).
    pub join_secret: Secret32,
    /// Must equal the sender of the announcement (receivers drop it otherwise).
    pub created_by: MemberId,
    /// The channel's MLS group ID. Binds the name to one group: joiners reject GroupInfo
    /// and Welcomes for this name that carry any other group ID (SPEC §8.1).
    pub group_id: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkSnapshot {
    pub network_name: String,
    /// Root for per-member KP stores and Welcome inboxes. POC: never rotated.
    pub network_secret: Secret32,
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

    #[test]
    fn roundtrip() {
        let m = AppMessage::new(AppBody::StateSnapshot(NetworkSnapshot {
            network_name: "fnet".into(),
            network_secret: Secret32::random(),
            nicks: vec![(MemberId::random(), "vince".into())],
            ops: vec![],
            channels: vec![ChannelAnnouncement {
                name: "#general".into(),
                topic: "hi".into(),
                join_secret: Secret32::random(),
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
