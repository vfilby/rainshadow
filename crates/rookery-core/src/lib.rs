//! rookery-core: the client engine. Owns identities, MLS groups, mailbox polling and
//! local history. UI-agnostic; the TUI (and any future GUI) talks only to [`api`].
//!
//! Public contract: [`api`] (Client, events, buffer types) and [`transport`] (server access).
//! Everything else is private to the core builder.

pub mod api;
mod engine;
mod provider;
mod store;
pub mod transport;

pub use api::*;
pub use rookery_proto::ids::{Fingerprint, MemberId, MsgId};
