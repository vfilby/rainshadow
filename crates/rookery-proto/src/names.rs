//! IRC-ish name rules. Names are plaintext only on clients; the server never sees them.

use crate::{ProtoError, Result};

pub const MAX_NICK_LEN: usize = 16;
pub const MAX_CHANNEL_LEN: usize = 32;
pub const MAX_NETWORK_NAME_LEN: usize = 64;
pub const MAX_TOPIC_LEN: usize = 390;

/// Nick: 1–16 chars, starts with a letter or one of `[]\`_^{|}`, then also digits and `-`.
pub fn validate_nick(n: &str) -> Result<()> {
    let special = |c: char| "[]\\`_^{|}".contains(c);
    let mut chars = n.chars();
    let ok = match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || special(c) => {
            chars.all(|c| c.is_ascii_alphanumeric() || special(c) || c == '-')
        }
        _ => false,
    };
    if ok && n.len() <= MAX_NICK_LEN {
        Ok(())
    } else {
        Err(ProtoError::Name(format!("invalid nick {n:?}")))
    }
}

/// Channel: `#` + 1–31 of `[a-z0-9_-]` (lowercase; use [`normalize_channel`] first).
pub fn validate_channel(c: &str) -> Result<()> {
    let ok = c.len() <= MAX_CHANNEL_LEN
        && c.strip_prefix('#').is_some_and(|r| {
            !r.is_empty()
                && r.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        });
    if ok {
        Ok(())
    } else {
        Err(ProtoError::Name(format!("invalid channel {c:?}")))
    }
}

/// Lowercase and add a leading `#` if missing.
pub fn normalize_channel(c: &str) -> String {
    let c = c.trim().to_ascii_lowercase();
    if c.starts_with('#') { c } else { format!("#{c}") }
}

pub fn validate_network_name(n: &str) -> Result<()> {
    if !n.trim().is_empty() && n.len() <= MAX_NETWORK_NAME_LEN && !n.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(ProtoError::Name(format!("invalid network name {n:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        assert!(validate_nick("vince").is_ok());
        assert!(validate_nick("[away]_x-1").is_ok());
        assert!(validate_nick("1abc").is_err());
        assert!(validate_nick("").is_err());
        assert!(validate_nick("aaaaaaaaaaaaaaaaa").is_err());
        assert_eq!(normalize_channel("General"), "#general");
        assert!(validate_channel("#general").is_ok());
        assert!(validate_channel("#").is_err());
        assert!(validate_channel("#Gen").is_err());
        assert!(validate_network_name("fnet").is_ok());
    }
}
