//! Input-line parsing lives in the shared `rookery-commands` crate (used by the TUI and the
//! desktop app). Re-exported so `crate::command::…` keeps working.
pub use rookery_commands::*;
