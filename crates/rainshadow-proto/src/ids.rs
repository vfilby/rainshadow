//! Fixed-size identifiers and secrets.
//!
//! All of these serialize as base64url strings in JSON and as raw bytes in postcard.

use rand::RngCore;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Result, b64};

macro_rules! fixed_bytes {
    ($(#[$m:meta])* $name:ident, $n:expr, redact = $redact:expr) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub [u8; $n]);

        impl $name {
            pub const LEN: usize = $n;

            /// Fresh value from the OS CSPRNG.
            pub fn random() -> Self {
                let mut b = [0u8; $n];
                rand::rngs::OsRng.fill_bytes(&mut b);
                Self(b)
            }
            pub fn as_bytes(&self) -> &[u8; $n] {
                &self.0
            }
            pub fn to_b64(&self) -> String {
                b64::encode(&self.0)
            }
            pub fn from_b64(s: &str) -> Result<Self> {
                b64::decode_array::<$n>(s).map(Self)
            }
            pub fn from_slice(s: &[u8]) -> Result<Self> {
                let a: [u8; $n] = s.try_into().map_err(|_| crate::ProtoError::Length {
                    expected: $n,
                    got: s.len(),
                })?;
                Ok(Self(a))
            }
            /// Lowercase hex, used for display/prefix matching in the TUI.
            pub fn to_hex(&self) -> String {
                self.0.iter().map(|b| format!("{b:02x}")).collect()
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                if $redact {
                    write!(f, concat!(stringify!($name), "(<redacted>)"))
                } else {
                    write!(f, concat!(stringify!($name), "({})"), &self.to_hex()[..16.min(2 * $n)])
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                if s.is_human_readable() {
                    s.serialize_str(&self.to_b64())
                } else {
                    s.serialize_bytes(&self.0)
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                if d.is_human_readable() {
                    let s = String::deserialize(d)?;
                    Self::from_b64(&s).map_err(serde::de::Error::custom)
                } else {
                    let v = crate::b64::serde_bytes_compat::deserialize(d)?;
                    Self::from_slice(&v).map_err(serde::de::Error::custom)
                }
            }
        }
    };
}

fixed_bytes!(
    /// 32-byte opaque mailbox address. The only identifier the server ever sees.
    /// Always derived (SPEC §4); never chosen to be meaningful.
    MailboxId, 32, redact = false
);

fixed_bytes!(
    /// 16-byte network ID assigned by the server when a network is created (SPEC §7.1).
    /// Scopes the network's objects on the server (`kdf::scoped_id`); it is not the MLS
    /// group ID, which the server never sees.
    ServerNetId, 16, redact = false
);

fixed_bytes!(
    /// 16-byte random pseudonymous member ID, unique per (person, network).
    /// Used as the MLS BasicCredential identity. Never sent to the server in the clear.
    MemberId, 16, redact = false
);

fixed_bytes!(
    /// 32-byte message ID: SHA-256 over the app message (see [`crate::kdf::msg_id`]).
    MsgId, 32, redact = false
);

fixed_bytes!(
    /// 32-byte symmetric seal key for the outer envelope (SPEC §5).
    SealKey, 32, redact = true
);

fixed_bytes!(
    /// 32-byte long-lived secret (network secret, channel join secret, invite secret).
    Secret32, 32, redact = true
);

fixed_bytes!(
    /// 16-byte identity fingerprint: SHA-256("rainshadow/v1/fp" || sig_pubkey)[..16].
    /// Display as 8 groups of 4 hex chars for safety-number comparison.
    Fingerprint, 16, redact = false
);

impl Fingerprint {
    /// `abcd 1234 ...` grouped display.
    pub fn grouped(&self) -> String {
        let h = self.to_hex();
        h.as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl MsgId {
    /// True if `prefix` (hex, case-insensitive) is a prefix of this id's hex form.
    pub fn matches_prefix(&self, prefix: &str) -> bool {
        !prefix.is_empty() && self.to_hex().starts_with(&prefix.to_ascii_lowercase())
    }
}
