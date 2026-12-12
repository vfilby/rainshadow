//! Fixed-size identifiers and secrets.
//!
//! All of these serialize as base64url strings in JSON and as raw bytes in postcard.

use rand::RngCore;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{Result, b64};

/// Fixed-size byte newtypes.
///
/// `redact = false` makes a plain identifier: `Copy`, hex in `Debug`. `secret` makes a
/// key or secret: not `Copy`, so every duplicate is a visible `.clone()`; redacted in
/// `Debug`; and wiped when dropped (`Zeroize` + `ZeroizeOnDrop`). Both kinds share the
/// same wire format (raw bytes in postcard, base64url in JSON).
macro_rules! fixed_bytes {
    ($(#[$m:meta])* $name:ident, $n:expr, redact = false) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub [u8; $n]);

        fixed_bytes!(@impls $name, $n, false);
    };
    ($(#[$m:meta])* $name:ident, $n:expr, secret) => {
        $(#[$m])*
        #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub [u8; $n]);

        impl Zeroize for $name {
            fn zeroize(&mut self) {
                self.0.zeroize();
            }
        }

        impl Drop for $name {
            fn drop(&mut self) {
                self.zeroize();
            }
        }

        impl ZeroizeOnDrop for $name {}

        fixed_bytes!(@impls $name, $n, true);
    };
    (@impls $name:ident, $n:expr, $redact:expr) => {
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
    SealKey, 32, secret
);

fixed_bytes!(
    /// 32-byte long-lived secret (network secret, channel join secret, invite secret).
    Secret32, 32, secret
);

// Pinned (issue #31): secrets are never silently copied and are wiped on drop. A
// `Copy` type can't implement `Drop`, so this also holds for every struct that holds one.
static_assertions::assert_not_impl_any!(Secret32: Copy);
static_assertions::assert_not_impl_any!(SealKey: Copy);
static_assertions::assert_impl_all!(Secret32: Zeroize, ZeroizeOnDrop);
static_assertions::assert_impl_all!(SealKey: Zeroize, ZeroizeOnDrop);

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

    /// A made-up name for the device with this key fingerprint, like `amber-heron`: what a
    /// device is called until its owner names it (SPEC §3.2). Everyone works out the same
    /// name from the fingerprint, so nothing is sent. A label to tell devices apart, not a
    /// check: 4096 names exist, so two devices can share one, and only the fingerprint
    /// says which key it is.
    pub fn moniker(&self) -> String {
        let adjective = MONIKER_ADJECTIVES[(self.0[14] & 63) as usize];
        let noun = MONIKER_NOUNS[(self.0[15] & 63) as usize];
        format!("{adjective}-{noun}")
    }
}

/// [`Fingerprint::moniker`]'s words. Changing or reordering them renames every unnamed
/// device, on every client that has the change and on none that doesn't.
const MONIKER_ADJECTIVES: [&str; 64] = [
    "amber", "ashen", "bold", "brisk", "calm", "clever", "coral", "cosy", "crisp", "dapper", "dusky", "eager",
    "early", "faint", "fleet", "foggy", "fond", "frosty", "gentle", "glad", "golden", "grand", "hazel", "hazy",
    "humble", "indigo", "ivory", "jade", "jolly", "keen", "kind", "late", "lively", "lucky", "mellow", "merry",
    "misty", "mossy", "nimble", "noble", "odd", "pale", "patient", "plucky", "proud", "quick", "quiet", "rainy",
    "rosy", "rustic", "salty", "shy", "silver", "sleepy", "snowy", "spry", "stout", "sunny", "swift", "tidal",
    "tidy", "velvet", "wild", "windy",
];
const MONIKER_NOUNS: [&str; 64] = [
    "alder", "aspen", "badger", "bay", "beacon", "birch", "brook", "cedar", "cliff", "cove", "crane", "creek",
    "dune", "eagle", "elk", "ember", "falcon", "fern", "finch", "fjord", "fox", "gull", "harbor", "hare", "heron",
    "hollow", "inlet", "island", "jay", "kelp", "kestrel", "lark", "loon", "lynx", "maple", "marsh", "marten",
    "meadow", "moss", "moth", "orca", "osprey", "otter", "owl", "pebble", "pine", "plover", "puffin", "raven",
    "reef", "ridge", "river", "robin", "salmon", "seal", "sparrow", "spruce", "tern", "thistle", "tide", "willow",
    "wolf", "wren", "yew",
];

impl MsgId {
    /// True if `prefix` (hex, case-insensitive) is a prefix of this id's hex form.
    pub fn matches_prefix(&self, prefix: &str) -> bool {
        !prefix.is_empty() && self.to_hex().starts_with(&prefix.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod secret_tests {
    use super::*;

    /// Pinned: dropping `Copy` (issue #31) must not touch the wire format. A secret is still
    /// a length-prefixed byte string in postcard and base64url in JSON, byte for byte the
    /// same as an identifier of the same length.
    #[test]
    fn secrets_keep_their_wire_format() {
        let s = Secret32([7u8; 32]);
        let mut want = vec![32u8];
        want.extend_from_slice(&[7u8; 32]);
        assert_eq!(postcard::to_allocvec(&s).unwrap(), want);
        assert_eq!(postcard::from_bytes::<Secret32>(&want).unwrap(), s);
        assert_eq!(postcard::to_allocvec(&SealKey([7u8; 32])).unwrap(), want);
        assert_eq!(postcard::from_bytes::<SealKey>(&want).unwrap(), SealKey([7u8; 32]));
        assert_eq!(postcard::to_allocvec(&MailboxId([7u8; 32])).unwrap(), want, "same as an identifier");
        // inside an Option, as NetworkRec stores them
        let mut want_some = vec![1u8];
        want_some.extend_from_slice(&want);
        assert_eq!(postcard::to_allocvec(&Some(s.clone())).unwrap(), want_some);
        assert_eq!(postcard::from_bytes::<Option<Secret32>>(&want_some).unwrap(), Some(s.clone()));
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(j, format!("\"{}\"", s.to_b64()));
        assert_eq!(serde_json::from_str::<Secret32>(&j).unwrap(), s);
    }

    /// Issue #31: a secret is wiped when it is zeroized and when it is dropped, and a clone
    /// is a separate value that is wiped on its own.
    #[test]
    fn secrets_are_wiped_on_drop() {
        let mut s = Secret32([7u8; 32]);
        let c = s.clone();
        s.zeroize();
        assert_eq!(s.0, [0u8; 32]);
        assert_eq!(c.0, [7u8; 32], "a clone is its own copy");

        for bytes in [[9u8; 32], [0xffu8; 32]] {
            let mut k = std::mem::ManuallyDrop::new(SealKey(bytes));
            let p: *const [u8; 32] = &k.0;
            // SAFETY: `k` is dropped exactly once here. `ManuallyDrop` keeps the storage
            // alive and valid to read afterwards, and `Drop` just wrote initialized bytes
            // into it; `[u8; 32]` has no invalid bit patterns.
            let after = unsafe {
                std::mem::ManuallyDrop::drop(&mut k);
                std::ptr::read(p)
            };
            assert_eq!(after, [0u8; 32], "wiped on drop");
        }
    }

    /// Secrets still redact in `Debug`, so a clone that reaches a log line shows nothing.
    #[test]
    fn secrets_redact_in_debug() {
        let s = Secret32([7u8; 32]);
        assert_eq!(format!("{s:?}"), "Secret32(<redacted>)");
        assert_eq!(format!("{:?}", SealKey([7u8; 32])), "SealKey(<redacted>)");
        assert_eq!(format!("{:?}", MailboxId([7u8; 32])), "MailboxId(0707070707070707)");
    }
}

#[cfg(test)]
mod moniker_tests {
    use super::*;

    #[test]
    fn monikers_are_stable_distinct_words() {
        // Pinned: a changed word list would rename everyone's unnamed devices.
        let mut fp = [0u8; 16];
        assert_eq!(Fingerprint(fp).moniker(), "amber-alder");
        fp[14] = 0x45; // & 63 = 5
        fp[15] = 0xd8; // & 63 = 24
        assert_eq!(Fingerprint(fp).moniker(), "clever-heron");
        fp[0] = 0xff; // only the last two bytes count
        assert_eq!(Fingerprint(fp).moniker(), "clever-heron");
        for words in [&MONIKER_ADJECTIVES, &MONIKER_NOUNS] {
            let mut seen = std::collections::HashSet::new();
            for w in words.iter() {
                assert!(seen.insert(*w), "{w} twice");
                assert!(w.len() >= 3 && w.chars().all(|c| c.is_ascii_lowercase()), "{w}");
            }
        }
        // no word reads as a fingerprint prefix (`/device remove` takes either)
        assert!(MONIKER_ADJECTIVES.iter().chain(&MONIKER_NOUNS).all(|w| !w.chars().all(|c| c.is_ascii_hexdigit())));
    }
}
