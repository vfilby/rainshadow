//! IRC-ish name rules. Names are plaintext only on clients; the server never sees them.

use crate::{ProtoError, Result};

pub const MAX_NICK_LEN: usize = 16;
pub const MAX_CHANNEL_LEN: usize = 32;
pub const MAX_NETWORK_NAME_LEN: usize = 64;
pub const MAX_TOPIC_LEN: usize = 390;
/// Sidebar group a listed channel is filed under (bytes).
pub const MAX_CHANNEL_GROUP_LEN: usize = 32;
/// Privmsg / action / edit text, in bytes. Longer remote messages are dropped on receipt.
pub const MAX_TEXT_LEN: usize = 4096;
/// Part reason, in bytes.
pub const MAX_REASON_LEN: usize = 390;
/// One reaction "emoji", in bytes.
pub const MAX_REACTION_LEN: usize = 32;
/// Distinct reactions kept per message.
pub const MAX_REACTIONS_PER_LINE: usize = 32;
/// A bot's activity line (`AppBody::Activity`), in bytes. Longer ones are dropped on receipt.
pub const MAX_ACTIVITY_LEN: usize = 64;

/// Invisible formatting characters that can reorder or hide text in a terminal (bidi
/// controls, zero-width characters, BOM, tags). Zero-width joiner (U+200D) is kept: emoji
/// sequences need it.
pub fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}'
        | '\u{200B}' | '\u{200C}' | '\u{200E}' | '\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}'
        | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
        | '\u{E0000}'..='\u{E007F}')
}

/// `s` without control characters and [`is_format_char`] characters.
pub fn strip_unsafe(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !is_format_char(*c))
        .collect()
}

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

/// Channel: `#` + 1–31 of `[a-z0-9_-]` (lowercase; use [`normalize_channel`] first). `~` is
/// never part of a name: it separates a closed channel's tag (`crate::chantag`).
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
    if !n.trim().is_empty()
        && n.len() <= MAX_NETWORK_NAME_LEN
        && !n.chars().any(|c| c.is_control() || is_format_char(c))
    {
        Ok(())
    } else {
        Err(ProtoError::Name(format!("invalid network name {n:?}")))
    }
}

/// Channel group (the sidebar section a listed channel is filed under): free text, 1–32
/// bytes, no leading/trailing space, no control or bidi/format characters. Case is kept.
pub fn validate_channel_group(g: &str) -> Result<()> {
    if !g.is_empty()
        && g.len() <= MAX_CHANNEL_GROUP_LEN
        && g.trim() == g
        && !g.chars().any(|c| c.is_control() || is_format_char(c))
    {
        Ok(())
    } else {
        Err(ProtoError::Name(format!("invalid channel group {g:?}")))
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
        assert!(validate_channel_group("Projects").is_ok());
        assert!(validate_channel_group("Social & games").is_ok());
        assert!(validate_channel_group("").is_err());
        assert!(validate_channel_group(" pad").is_err());
        assert!(validate_channel_group("a\u{202e}b").is_err());
        assert!(validate_channel_group(&"x".repeat(33)).is_err());
        assert!(validate_channel("#Gen").is_err());
        assert!(validate_channel("#gen~abcdef").is_err());
        assert!(validate_network_name("fnet").is_ok());
        assert!(validate_network_name("f\u{202E}tenf").is_err());
        assert_eq!(strip_unsafe("a\u{202E}b\u{200B}c\x1b[31m"), "abc[31m");
        assert_eq!(strip_unsafe("🧑\u{200D}🔬"), "🧑\u{200D}🔬");
    }
}
