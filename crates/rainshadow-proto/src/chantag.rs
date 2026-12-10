//! Channel display names (SPEC §8.2a). A channel *is* its MLS group; its name is only a
//! label, and any number of channels may share one. Open channels show the bare `#name` (the
//! network directory keeps open names unique). Closed channels always show
//! `#name~<tag>`, where the tag is derived from the group ID, so every member sees the same
//! name and it never depends on which other channels the viewer is in.
//!
//! tag = lowercase base32 (RFC 4648 alphabet, no padding) of
//! `SHA-256("rainshadow/v2/chan-tag" || group_id)`: 52 characters, of which the first
//! [`MIN_TAG_LEN`] are shown. Only if two of *my* closed channels with the same name also
//! share those characters do they show a longer prefix, git-style ([`tag_lens`]); nothing
//! is refused or announced.

use sha2::{Digest, Sha256};

/// Derivation label of the tag.
pub const TAG_LABEL: &[u8] = b"rainshadow/v2/chan-tag";
/// Tag characters shown (and the shortest prefix accepted as input).
pub const MIN_TAG_LEN: usize = 6;
/// Full tag length: 256 bits in base32.
pub const TAG_LEN: usize = 52;
/// Separates a closed channel's name from its tag. Never valid inside a channel name.
pub const TAG_SEP: char = '~';

const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Lowercase RFC 4648 base32 without padding.
pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// The full ([`TAG_LEN`]-character) tag of a channel group.
pub fn channel_tag(group_id: &[u8]) -> String {
    let d = Sha256::new()
        .chain_update(TAG_LABEL)
        .chain_update(group_id)
        .finalize();
    base32(&d)
}

/// Is `s` a well-formed tag prefix as typed (base32 alphabet; any length)?
pub fn is_tag_text(s: &str) -> bool {
    s.bytes().all(|b| ALPHABET.contains(&b))
}

/// `#name~<first len chars of tag>`.
pub fn display_closed(name: &str, tag: &str, len: usize) -> String {
    format!(
        "{name}{TAG_SEP}{}",
        &tag[..len.clamp(MIN_TAG_LEN, tag.len())]
    )
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

/// One of my channels, for [`tag_lens`] and [`resolve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chan<'a> {
    /// The label name, with `#`.
    pub name: &'a str,
    /// Full tag for closed channels, `None` for open ones.
    pub tag: Option<&'a str>,
}

/// How many tag characters to show for each channel (0 for open ones): [`MIN_TAG_LEN`],
/// unless another closed channel of mine with the same name shares that prefix; then one
/// more than the longest prefix they share (git's shortest unique prefix). Only the
/// colliding channels change.
pub fn tag_lens(chans: &[Chan]) -> Vec<usize> {
    chans
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let Some(t) = c.tag else { return 0 };
            let longest = chans
                .iter()
                .enumerate()
                .filter(|(j, o)| *j != i && o.name == c.name)
                .filter_map(|(_, o)| o.tag)
                .map(|o| common_prefix(t, o))
                .max()
                .unwrap_or(0);
            (longest + 1).clamp(MIN_TAG_LEN, t.len())
        })
        .collect()
}

/// Display name of every channel (same order), per [`tag_lens`].
pub fn display_names(chans: &[Chan]) -> Vec<String> {
    chans
        .iter()
        .zip(tag_lens(chans))
        .map(|(c, len)| match c.tag {
            Some(t) => display_closed(c.name, t, len),
            None => c.name.to_string(),
        })
        .collect()
}

/// Outcome of [`resolve`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// Index into the channel list.
    One(usize),
    /// Nothing of mine matches.
    None,
    /// Several match; indices, for listing them by display name.
    Ambiguous(Vec<usize>),
    /// Malformed input (e.g. a tag shorter than [`MIN_TAG_LEN`]); display-ready reason.
    Invalid(String),
}

/// Resolve typed input (normalized: lowercase, leading `#`) against my channels.
/// * `#name~tag`: closed channels named `#name` whose full tag starts with `tag`
///   (at least [`MIN_TAG_LEN`] characters); must be exactly one.
/// * `#name`: the open channel of that name if I'm in one (its display name is exactly
///   that); otherwise my only closed channel of that name; several → ambiguous.
///
/// Input never changes what is displayed.
pub fn resolve(input: &str, chans: &[Chan]) -> Resolved {
    let (name, tag) = match input.split_once(TAG_SEP) {
        Some((n, t)) => (n, Some(t)),
        None => (input, None),
    };
    let hits: Vec<usize> = match tag {
        Some(t) => {
            if t.len() < MIN_TAG_LEN || !is_tag_text(t) {
                return Resolved::Invalid(format!(
                    "{input}: a channel tag is at least {MIN_TAG_LEN} characters of a-z and 2-7"
                ));
            }
            chans
                .iter()
                .enumerate()
                .filter(|(_, c)| c.name == name && c.tag.is_some_and(|ct| ct.starts_with(t)))
                .map(|(i, _)| i)
                .collect()
        }
        None => {
            let named = |open: bool| -> Vec<usize> {
                chans
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.name == name && c.tag.is_none() == open)
                    .map(|(i, _)| i)
                    .collect()
            };
            let open = named(true);
            if open.is_empty() { named(false) } else { open }
        }
    };
    match hits.as_slice() {
        [] => Resolved::None,
        [one] => Resolved::One(*one),
        _ => Resolved::Ambiguous(hits),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_rfc4648_vectors() {
        // RFC 4648 §10, lowercased, padding dropped.
        for (i, o) in [
            ("", ""),
            ("f", "my"),
            ("fo", "mzxq"),
            ("foo", "mzxw6"),
            ("foob", "mzxw6yq"),
            ("fooba", "mzxw6ytb"),
            ("foobar", "mzxw6ytboi"),
        ] {
            assert_eq!(base32(i.as_bytes()), o, "{i:?}");
        }
        assert_eq!(base32(&[0xff; 5]), "77777777");
    }

    #[test]
    fn tag_vectors() {
        // Fixed group IDs → fixed tags (clients must agree byte for byte).
        assert_eq!(
            channel_tag(&[0u8; 16]),
            "n7edv4pgjcdmgxnpell7hz7yjmweorkyqpm35ls5yfbx2ukir4fq"
        );
        assert_eq!(
            channel_tag(&(0u8..16).collect::<Vec<_>>()),
            "y7spaqhr4bzxhk6srf4j55pel6qz7isbyh332nzdktgctj7hgpqa"
        );
        let t = channel_tag(b"anything");
        assert_eq!(t.len(), TAG_LEN);
        assert!(is_tag_text(&t));
        assert_eq!(display_closed("#offshore", &t, 6), format!("#offshore~{}", &t[..6]));
        // Never shorter than the minimum.
        assert_eq!(display_closed("#offshore", &t, 2), format!("#offshore~{}", &t[..6]));
    }

    fn ch<'a>(name: &'a str, tag: Option<&'a str>) -> Chan<'a> {
        Chan { name, tag }
    }

    const A: &str = "abcdefghij2222222222222222222222222222222222222222aa";
    const B: &str = "abcdefgxyz2222222222222222222222222222222222222222aa";
    const C: &str = "zzzzzzzzzz2222222222222222222222222222222222222222aa";

    #[test]
    fn collisions_extend_only_the_colliding_channels() {
        let chans = [
            ch("#c", Some(A)),
            ch("#c", Some(B)), // shares "abcdefg" with A
            ch("#c", Some(C)),
            ch("#d", Some(A)), // same tag, other name: no collision
            ch("#c", None),
        ];
        assert_eq!(tag_lens(&chans), vec![8, 8, 6, 6, 0]);
        assert_eq!(
            display_names(&chans),
            vec!["#c~abcdefgh", "#c~abcdefgx", "#c~zzzzzz", "#d~abcdef", "#c"]
        );
        // Without the collision partner, A shows the minimum again.
        assert_eq!(
            display_names(&[chans[0], chans[2]]),
            vec!["#c~abcdef", "#c~zzzzzz"]
        );
    }

    #[test]
    fn resolution() {
        let chans = [
            ch("#c", Some(A)),
            ch("#c", Some(B)),
            ch("#solo", Some(C)),
            ch("#open", None),
            ch("#open", Some(A)),
        ];
        // Bare names.
        assert_eq!(resolve("#solo", &chans), Resolved::One(2));
        assert_eq!(resolve("#open", &chans), Resolved::One(3));
        assert_eq!(resolve("#c", &chans), Resolved::Ambiguous(vec![0, 1]));
        assert_eq!(resolve("#none", &chans), Resolved::None);
        // Tags: any unique prefix of at least the minimum, matched on the full tag.
        assert_eq!(resolve("#c~abcdefgh", &chans), Resolved::One(0));
        assert_eq!(resolve("#c~abcdefgx", &chans), Resolved::One(1));
        assert_eq!(
            resolve("#c~abcdef", &chans),
            Resolved::Ambiguous(vec![0, 1])
        );
        assert_eq!(resolve(&format!("#c~{A}"), &chans), Resolved::One(0));
        assert_eq!(resolve("#open~abcdef", &chans), Resolved::One(4));
        assert_eq!(resolve("#solo~zzzzzzzzzz2", &chans), Resolved::One(2));
        assert_eq!(resolve("#solo~zzzzzy", &chans), Resolved::None);
        assert!(matches!(resolve("#c~abc", &chans), Resolved::Invalid(_)));
        assert!(matches!(
            resolve("#c~abcdef1", &chans),
            Resolved::Invalid(_)
        ));
    }
}
