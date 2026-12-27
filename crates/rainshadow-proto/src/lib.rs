//! rainshadow-proto: everything the server and clients must agree on byte-for-byte.
//!
//! * [`ids`]: fixed-size identifiers (mailbox IDs, member IDs, message IDs, secrets).
//! * [`kdf`]: derivation of mailbox IDs and seal keys (SPEC.md §4).
//! * [`seal`]: the outer envelope (padding + XChaCha20-Poly1305) every stored blob uses (SPEC.md §5).
//! * [`wire`]: the [`wire::Payload`] carried inside a sealed envelope.
//! * [`app`]: application messages carried inside MLS application messages (SPEC.md §8).
//! * [`api`]: HTTP request/response bodies and paths for the server (SPEC.md §6).
//! * [`invite`]: `rainshadow://` invite and creation links (SPEC.md §7).
//! * [`label`]: the in-MLS group label (channel name, open/closed, query; SPEC.md §8.2).
//! * [`chantag`]: closed-channel tags and display names, channel input resolution (SPEC.md §8.2a).
//! * [`files`]: shared files: chunking, chunk slots and keys (SPEC.md §8.8).
//! * [`names`]: nick / channel name validation.
//! * [`wake`]: notifications: wake capabilities, sealed previews, push relay API (SPEC.md §8.9).
//! * [`recovery`]: the recovery key, per-network recovery bindings and signed permissions (SPEC.md §3.3).
//! * [`hook`]: webhooks: per-epoch hook keys, pointers, key chains, hook envelopes (SPEC.md §8.12).

pub mod api;
pub mod app;
pub mod avatar;
pub mod b64;
pub mod chantag;
pub mod epoch;
pub mod files;
pub mod hook;
pub mod ids;
pub mod invite;
pub mod kdf;
pub mod kpstore;
pub mod label;
pub mod names;
pub mod recovery;
pub mod seal;
pub mod wake;
pub mod wire;

/// Server API version: `ServerInfo::protocol` (the paths stayed `/v2/...`). v2 (with client
/// protocol v3): per-network write keys and scoped objects. v3: signed epoch mailboxes
/// (`epoch`): appends to them carry a signature by an epoch key, commits are no longer
/// flagged, and the server refuses the old commit flag. v4: owner-bound KeyPackage stores
/// (`kpstore`): signed deposits and counts, claim tokens, last-resort KeyPackages. The
/// derivation labels kept their own versions (`rainshadow/v1/...` to `rainshadow/v5/...`).
pub const PROTOCOL_VERSION: &str = "v4";

/// Client-to-client protocol revision (SPEC.md, top). Invite links carry `v=<this>` and
/// local state records it; anything else is refused with a clear error. v2: group labels
/// moved from the Welcome envelope into MLS (review M1). v3: per-network write keys,
/// rotation on removal (review M2, M5).
pub const CLIENT_PROTOCOL: u32 = 3;

/// The MLS ciphersuite every rainshadow group uses: X-Wing (X25519 + ML-KEM-768) KEM,
/// ChaCha20-Poly1305, SHA-256, Ed25519. IANA/draft codepoint 0x004D.
/// (Kept as a raw codepoint so this crate does not depend on openmls.)
pub const MLS_CIPHERSUITE_CODEPOINT: u16 = 0x004D;

/// Errors produced by this crate.
#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    #[error("invalid base64")]
    Base64,
    #[error("invalid length: expected {expected}, got {got}")]
    Length { expected: usize, got: usize },
    #[error("encoding error: {0}")]
    Encoding(String),
    #[error("seal/open failed")]
    Seal,
    #[error("unsupported envelope version {0}")]
    EnvelopeVersion(u8),
    #[error("payload too large")]
    TooLarge,
    #[error("invalid invite link: {0}")]
    Invite(String),
    #[error("invalid name: {0}")]
    Name(String),
    /// A recovery key that doesn't parse, or doesn't fit the identity it was typed for.
    #[error("{0}")]
    Recovery(String),
}

pub type Result<T> = std::result::Result<T, ProtoError>;
