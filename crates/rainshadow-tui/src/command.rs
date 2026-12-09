//! Input-line parsing lives in the shared `rainshadow-commands` crate (used by the TUI and the
//! desktop app). Re-exported so `crate::command::…` keeps working.
pub use rainshadow_commands::*;
