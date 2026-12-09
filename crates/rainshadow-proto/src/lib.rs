//! rainshadow-proto: everything the server and clients must agree on byte-for-byte.
//!
//! * [`ids`]: fixed-size identifiers (mailbox IDs, member IDs, message IDs, secrets).
//! * [`kdf`]: derivation of mailbox IDs and seal keys (SPEC.md §4).
//! * [`seal`]: the outer envelope (padding + XChaCha20-Poly1305) every stored blob uses (SPEC.md §5).
//! * [`wire`]: the [`wire::Payload`] carried inside a sealed envelope.
//! * [`app`]: application messages carried inside MLS application messages (SPEC.md §8).
//! * [`api`]: HTTP request/response bodies and paths for the server (SPEC.md §6).
//! * [`invite`]: `rainshadow://` invite links (SPEC.md §7).
//! * [`names`]: nick / channel name validation.

pub mod api;
pub mod app;
pub mod b64;
pub mod ids;
pub mod invite;
pub mod kdf;
pub mod names;
pub mod seal;
pub mod wire;

/// Protocol version string; appears in labels (`rainshadow/v1/...`) and `GET /v1/info`.
pub const PROTOCOL_VERSION: &str = "v1";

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
}

pub type Result<T> = std::result::Result<T, ProtoError>;
