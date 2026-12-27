//! Avatars (SPEC §8.14): a member's picture, shown beside their nick. Normative limits and
//! the receive check; the client shrinks pictures before sending (`rainshadow-core`).
//!
//! An avatar travels inline in [`crate::app::AppBody::Avatar`] in the network group, so it
//! needs no chunks, no server change and nothing that outlives the network secret. It is
//! one member's claim about themselves, like their nick.

use serde::{Deserialize, Serialize};

use crate::files;

/// Largest avatar on the wire, in bytes. Clients send a 256 px picture of a few dozen KB.
pub const MAX_AVATAR_BYTES: usize = 48 * 1024;
/// Largest side a received avatar may declare, in pixels.
pub const MAX_AVATAR_SIDE: u32 = 512;
/// The side clients shrink pictures to before sending.
pub const AVATAR_SIDE: u32 = 256;

/// The body of `AppBody::Avatar`: the sender's picture, or `None` once they cleared it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Avatar {
    /// PNG, JPEG or WebP bytes ([`check`]).
    pub image: Option<Vec<u8>>,
    /// When the member set (or cleared) it, by their clock, ms since the Unix epoch. The
    /// newest per member wins, so a device that announces it again after a newcomer joins
    /// (or a device that hasn't caught up) never brings back an older picture.
    pub set_ms: u64,
}

/// The media type of an acceptable avatar, or `None`: PNG, JPEG or WebP by magic bytes
/// (whatever anyone claims; never GIF, which may move, or SVG), at most
/// [`MAX_AVATAR_BYTES`], declaring at most [`MAX_AVATAR_SIDE`] px on a side. Receivers drop
/// an `Avatar` whose image fails this.
pub fn check(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > MAX_AVATAR_BYTES {
        return None;
    }
    let kind = files::sniff_image(bytes)?;
    if kind == "image/gif" {
        return None;
    }
    let (w, h) = files::image_dimensions(bytes)?;
    (w <= MAX_AVATAR_SIDE && h <= MAX_AVATAR_SIDE).then_some(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG header declaring `w` × `h` (enough for the sniffers).
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    #[test]
    fn limits() {
        assert_eq!(check(&png(256, 256)), Some("image/png"));
        assert_eq!(check(&png(512, 300)), Some("image/png"));
        assert_eq!(check(&png(513, 10)), None, "too wide");
        assert_eq!(check(b"GIF89a\x10\x00\x10\x00"), None, "no GIFs");
        assert_eq!(check(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), None);
        let mut big = png(64, 64);
        big.resize(MAX_AVATAR_BYTES + 1, 0);
        assert_eq!(check(&big), None, "too big");
    }
}
