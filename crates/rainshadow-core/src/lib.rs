//! rainshadow-core: the client engine. Owns identities, MLS groups, mailbox polling and
//! local history. UI-agnostic; the TUI (and any future GUI) talks only to [`api`].
//!
//! Public contract: [`api`] (Client, events, buffer types) and [`transport`] (server access).
//! Everything else is private to the core builder.

pub mod api;
pub mod atrest;
mod engine;
mod policy;
mod provider;
pub mod push;
mod store;
pub mod transport;
mod treecheck;
pub mod update;

pub use api::*;
/// Shrink a picture as `Client::set_avatar` does (SPEC §8.14), to check it or preview it.
pub use engine::avatar::normalize as avatar_normalize;
pub use rainshadow_proto::api::KeyStatus;
pub use rainshadow_proto::ids::{Fingerprint, MemberId, MsgId};
/// For UIs: drop control and invisible formatting characters (bidi overrides,
/// zero-width characters) from remote strings before display.
pub use rainshadow_proto::names::{is_format_char, strip_unsafe};
/// Longest bot activity line ([`Client::set_activity`]), in bytes.
pub use rainshadow_proto::names::MAX_ACTIVITY_LEN;
/// Closed-channel tags and display names (SPEC §8.2a), for UIs and test backends.
pub use rainshadow_proto::chantag;
/// Shared-file helpers for UIs: `human_size`, `sniff_image`/`sniff_audio`/`sniff_pdf`,
/// `MAX_FILE_SIZE` (SPEC §8.8).
pub use rainshadow_proto::files;
