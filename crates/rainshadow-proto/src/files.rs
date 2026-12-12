//! Shared files (SPEC.md §8.8). A file is encrypted in chunks under a random per-file
//! secret and stored in server **slots**; the secret, name, type, size and hash travel in an
//! MLS application message ([`crate::app::FileShare`]), so only the group can find or read it.
//!
//! * Chunk *i* (0-based) holds plaintext bytes `[i·CHUNK_LEN, (i+1)·CHUNK_LEN)`.
//! * Its slot ID and seal key are [`chunk_keys`]`(secret, i)`: HKDF from the secret (static
//!   root, as for join secrets) with info `rainshadow/v1/mailbox/file` / `…/seal/file`
//!   followed by `u32be(i)`. So the message needs no list of slot IDs, and a chunk can't be
//!   moved to another index or file.
//! * The chunk is `seal(Payload::FileChunk(bytes))`: the ordinary outer envelope. A full chunk
//!   fills the 768 KiB bucket exactly (the largest under the server's 1 MiB cap), so all
//!   full chunks look alike; the last one is padded to its bucket like any blob.
//! * Receivers know the chunk count from `size`, and check every chunk's length and the
//!   SHA-256 of the whole file.

use sha2::{Digest, Sha256};

use crate::ids::{MailboxId, Secret32};
use crate::kdf::{self, MailboxKeys};
use crate::names;
use crate::seal;
use crate::wire::Payload;
use crate::{ProtoError, Result};

/// Plaintext bytes per chunk: a sealed full chunk is exactly 3 × 256 KiB of padded plaintext.
pub const CHUNK_LEN: usize = 768 * 1024 - 64;
/// Largest file a client sends or accepts: 64 MB (decimal, so it reads "64 MB" everywhere
/// [`human_size`] shows it).
pub const MAX_FILE_SIZE: u64 = 64_000_000;
/// File name, in bytes.
pub const MAX_FILE_NAME_LEN: usize = 255;
/// Media type, in bytes.
pub const MAX_MIME_LEN: usize = 127;

pub const INFO_MAILBOX_FILE: &[u8] = b"rainshadow/v1/mailbox/file";
pub const INFO_SEAL_FILE: &[u8] = b"rainshadow/v1/seal/file";

/// Slot ID and seal key of chunk `index` of the file with this secret.
pub fn chunk_keys(secret: &Secret32, index: u32) -> MailboxKeys {
    kdf::static_pair(secret, INFO_MAILBOX_FILE, INFO_SEAL_FILE, &index.to_be_bytes())
}

/// Number of chunks a file of `size` bytes has (0 for an empty file).
pub fn chunk_count(size: u64) -> u32 {
    size.div_ceil(CHUNK_LEN as u64) as u32
}

/// Plaintext length of chunk `index` of a file of `size` bytes.
pub fn chunk_len(size: u64, index: u32) -> usize {
    let start = index as u64 * CHUNK_LEN as u64;
    size.saturating_sub(start).min(CHUNK_LEN as u64) as usize
}

/// Seal chunk `index`; returns the slot to put it in and the sealed bytes.
pub fn seal_chunk(secret: &Secret32, index: u32, bytes: &[u8]) -> Result<(MailboxId, Vec<u8>)> {
    if bytes.len() > CHUNK_LEN {
        return Err(ProtoError::TooLarge);
    }
    let k = chunk_keys(secret, index);
    let sealed = seal::seal(&k.seal, &k.mailbox, &Payload::FileChunk(bytes.to_vec()))?;
    Ok((k.mailbox, sealed))
}

/// Open chunk `index` of a file of `size` bytes, fetched from its slot.
pub fn open_chunk(secret: &Secret32, size: u64, index: u32, sealed: &[u8]) -> Result<Vec<u8>> {
    let k = chunk_keys(secret, index);
    match seal::open(&k.seal, &k.mailbox, sealed)? {
        Payload::FileChunk(b) if b.len() == chunk_len(size, index) => Ok(b),
        _ => Err(ProtoError::Seal),
    }
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// A file name safe to show and to save under: no path separators, control or bidi/format
/// characters, no leading dots or outer spaces, at most [`MAX_FILE_NAME_LEN`] bytes (the
/// extension is kept when cutting). Never empty.
pub fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = names::strip_unsafe(name)
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':') { '_' } else { c })
        .collect();
    let mut s = cleaned.trim().trim_start_matches('.').trim().to_string();
    if s.len() > MAX_FILE_NAME_LEN {
        let ext = match s.rfind('.') {
            Some(i) if s.len() - i <= 16 => s[i..].to_string(),
            _ => String::new(),
        };
        let mut cut = MAX_FILE_NAME_LEN - ext.len();
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s = s.trim_end().to_string();
        s.push_str(&ext);
    }
    if s.is_empty() { "file".into() } else { s }
}

/// Media type for a file name, from its extension (`application/octet-stream` if unknown).
/// Informational only: receivers decide what to render from the bytes ([`sniff_image`]).
pub fn mime_for_name(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "key" => "application/vnd.apple.keynote",
        "pages" => "application/vnd.apple.pages",
        "numbers" => "application/vnd.apple.numbers",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
}

/// A valid media type field: printable ASCII without spaces, `type/subtype`, short.
pub fn valid_mime(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= MAX_MIME_LEN
        && m.bytes().all(|b| b.is_ascii_graphic())
        && m.split_once('/').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
}

/// Largest side, in pixels, of an image shown inline.
pub const MAX_IMAGE_SIDE: u32 = 8192;
/// Most pixels in an image shown inline: 8192 × 8192 (a 256 MiB RGBA bitmap).
pub const MAX_IMAGE_PIXELS: u64 = MAX_IMAGE_SIDE as u64 * MAX_IMAGE_SIDE as u64;

/// If `bytes` start like a raster image a viewer may show inline, its media type. Decided by
/// magic bytes, never by the sender's claimed type; SVG (scriptable) is never inline. The
/// header must also state the image's size ([`image_dimensions`]), at most
/// [`MAX_IMAGE_SIDE`] on a side and [`MAX_IMAGE_PIXELS`] in all: a 20000 × 20000 PNG is a
/// few KB on the wire and 1.6 GB decoded, which kills a phone app every time its line
/// scrolls into view. Oversized or headerless images are shown as a file card instead.
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    let kind = image_kind(bytes)?;
    let (w, h) = image_dimensions(bytes)?;
    (w > 0 && h > 0 && w <= MAX_IMAGE_SIDE && h <= MAX_IMAGE_SIDE && w as u64 * h as u64 <= MAX_IMAGE_PIXELS)
        .then_some(kind)
}

/// The media type `bytes` start as (PNG, JPEG, GIF or WebP), by magic bytes alone.
fn image_kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The `(width, height)` a PNG, JPEG, GIF or WebP header declares, read without decoding
/// anything. `None` if `bytes` aren't one of those or the header is cut short or malformed
/// (no decoder would show such a file either).
pub fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let u16be = |i: usize| Some(u16::from_be_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]) as u32);
    let u16le = |i: usize| Some(u16::from_le_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]) as u32);
    let u32be = |i: usize| Some(u32::from_be_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    let u24le = |i: usize| Some(u32::from_le_bytes([*bytes.get(i)?, *bytes.get(i + 1)?, *bytes.get(i + 2)?, 0]));
    match image_kind(bytes)? {
        // Signature, then the IHDR chunk: length, "IHDR", width, height (big-endian).
        "image/png" => {
            (bytes.get(12..16)? == b"IHDR").then_some(())?;
            Some((u32be(16)?, u32be(20)?))
        }
        // Logical screen descriptor right after the version: width, height (little-endian).
        "image/gif" => Some((u16le(6)?, u16le(8)?)),
        // Walk the marker segments to the first start-of-frame (SOF0–SOF15, except the
        // DHT/JPG/DAC markers that share the range): precision, height, width (big-endian).
        "image/jpeg" => {
            let mut i = 2;
            loop {
                // Fill bytes before a marker are allowed.
                while *bytes.get(i)? == 0xFF {
                    i += 1;
                }
                let marker = *bytes.get(i)?;
                i += 1;
                match marker {
                    0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                        return Some((u16be(i + 5)?, u16be(i + 3)?));
                    }
                    // Stand-alone markers without a length: RSTn, SOI, TEM.
                    0xD0..=0xD8 | 0x01 => {}
                    // End of image, or the entropy-coded data, before any frame header.
                    0xD9 | 0xDA => return None,
                    _ => {
                        let len = u16be(i)? as usize;
                        if len < 2 {
                            return None;
                        }
                        i += len;
                    }
                }
                // Another marker must follow right away.
                (*bytes.get(i)? == 0xFF).then_some(())?;
            }
        }
        // The first chunk after "WEBP" says which bitstream: lossy VP8 (frame tag, start
        // code, then 14-bit width and height), lossless VP8L (signature byte, then 14-bit
        // width-1 and height-1 packed), or extended VP8X (flags, then 24-bit canvas width-1
        // and height-1).
        "image/webp" => match bytes.get(12..16)? {
            b"VP8 " => {
                (bytes.get(23..26)? == [0x9D, 0x01, 0x2A]).then_some(())?;
                Some((u16le(26)? & 0x3FFF, u16le(28)? & 0x3FFF))
            }
            b"VP8L" => {
                (*bytes.get(20)? == 0x2F).then_some(())?;
                let b = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
                Some(((b & 0x3FFF) + 1, ((b >> 14) & 0x3FFF) + 1))
            }
            b"VP8X" => Some((u24le(24)? + 1, u24le(27)? + 1)),
            _ => None,
        },
        _ => None,
    }
}

/// If `bytes` start like audio a viewer may play (MP3, AAC/M4A, Ogg, WAV, FLAC), its media
/// type. By magic bytes only, like [`sniff_image`]; MP4 *video* brands are not audio.
pub fn sniff_audio(bytes: &[u8]) -> Option<&'static str> {
    let b = |i: usize| bytes.get(i).copied().unwrap_or(0);
    if bytes.starts_with(b"ID3") {
        Some("audio/mpeg")
    } else if bytes.starts_with(b"fLaC") {
        Some("audio/flac")
    } else if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Some("audio/wav")
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"M4A " | b"M4B ") {
        Some("audio/mp4")
    } else if b(0) == 0xFF && b(1) & 0xF6 == 0xF0 {
        // ADTS (raw AAC): sync, layer 00
        Some("audio/aac")
    } else if b(0) == 0xFF && b(1) & 0xE0 == 0xE0 && b(1) & 0x18 != 0x08 && b(1) & 0x06 != 0 && b(2) & 0xF0 != 0xF0 {
        // an MPEG audio frame without a tag: sync, valid version, layer and bitrate
        Some("audio/mpeg")
    } else {
        None
    }
}

/// `bytes` start like a PDF (`%PDF-`): the only test a viewer needs before handing them to a
/// sandboxed renderer. Never by the claimed type.
pub fn sniff_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

/// Kinds of file a client may hand to the OS's default app (open / `o`): PDF, plain text,
/// plain images, and the audio and video containers every supported OS plays with its own
/// decoder. Not apps, scripts, installers, shortcuts or archives (a file from someone else
/// must never run because a key was pressed), and not formats whose default handler is
/// macro-capable or third-party code: office documents, RTF, EPUB, HEIC, TIFF, Ogg, WebM,
/// Matroska. The in-app player still plays Ogg and Opus inline. Lower case, no dot.
pub const OPENABLE_EXTS: &[&str] = &[
    "pdf", "txt", "md", "csv", "json", "log", "png", "jpg", "jpeg", "gif", "webp", "bmp", "mp3", "m4a", "aac", "wav",
    "flac", "mp4", "mov", "m4v",
];

/// `name` (a sanitized file name or a path's last part) has an extension in [`OPENABLE_EXTS`].
pub fn openable_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, e)| !stem.is_empty() && OPENABLE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// `1.2 MB`, `340 KB`, `12 B` (decimal units, like Finder).
pub fn human_size(n: u64) -> String {
    if n < 1000 {
        return format!("{n} B");
    }
    let units = ["KB", "MB", "GB"];
    let mut v = n as f64 / 1000.0;
    let mut u = 0;
    while v >= 1000.0 && u < units.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if v < 10.0 {
        format!("{v:.1} {}", units[u])
    } else {
        format!("{v:.0} {}", units[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_chunk_fills_the_768k_bucket() {
        let s = Secret32::random();
        let (_, full) = seal_chunk(&s, 0, &vec![7u8; CHUNK_LEN]).unwrap();
        assert_eq!(full.len(), 1 + seal::NONCE_LEN + 3 * 262144 + seal::TAG_LEN);
        assert!(full.len() <= seal::MAX_SEALED_LEN);
        assert!(seal_chunk(&s, 0, &vec![7u8; CHUNK_LEN + 1]).is_err());
    }

    #[test]
    fn chunks_roundtrip_and_are_bound_to_index_and_file() {
        let s = Secret32::random();
        let size = CHUNK_LEN as u64 + 10;
        assert_eq!(chunk_count(size), 2);
        assert_eq!(chunk_count(0), 0);
        assert_eq!(chunk_len(size, 1), 10);
        let (id0, c0) = seal_chunk(&s, 0, &vec![1u8; CHUNK_LEN]).unwrap();
        let (id1, c1) = seal_chunk(&s, 1, &[2u8; 10]).unwrap();
        assert_ne!(id0, id1);
        assert_eq!(open_chunk(&s, size, 1, &c1).unwrap(), vec![2u8; 10]);
        assert!(open_chunk(&s, size, 0, &c1).is_err(), "moved to another index");
        assert!(open_chunk(&Secret32::random(), size, 1, &c1).is_err(), "other file");
        assert!(open_chunk(&s, size + 1, 1, &c1).is_err(), "truncated");
        assert_eq!(open_chunk(&s, size, 0, &c0).unwrap().len(), CHUNK_LEN);
    }

    #[test]
    fn names_are_sanitized() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(sanitize_file_name(".hidden"), "hidden");
        assert_eq!(sanitize_file_name("a\u{202E}gpj.exe"), "agpj.exe");
        assert_eq!(sanitize_file_name("  \n "), "file");
        let long = format!("{}.pdf", "é".repeat(300));
        let s = sanitize_file_name(&long);
        assert!(s.len() <= MAX_FILE_NAME_LEN && s.ends_with(".pdf"));
        assert_eq!(sanitize_file_name(&s), s);
    }

    // Headers only (nothing decodable): what `image_dimensions` reads and no more.
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }
    fn gif(w: u16, h: u16) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&[0xF7, 0, 0]);
        b
    }
    /// SOI, an APP0 (JFIF) segment, a DQT segment, then SOF0 (as cameras write them).
    fn jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        b.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        b.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00]);
        b.extend_from_slice(&[1u8; 64]);
        b.extend_from_slice(&[0xFF, 0xFF, 0xC0, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        b
    }
    fn webp(chunk: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WEBP".to_vec();
        b.extend_from_slice(chunk);
        b.extend_from_slice(&(body.len() as u32).to_le_bytes());
        b.extend_from_slice(body);
        b
    }
    fn webp_lossy(w: u16, h: u16) -> Vec<u8> {
        let mut body = vec![0x30, 0x01, 0x00, 0x9D, 0x01, 0x2A];
        body.extend_from_slice(&w.to_le_bytes());
        body.extend_from_slice(&h.to_le_bytes());
        webp(b"VP8 ", &body)
    }
    fn webp_lossless(w: u32, h: u32) -> Vec<u8> {
        let packed = (w - 1) | ((h - 1) << 14);
        let mut body = vec![0x2F];
        body.extend_from_slice(&packed.to_le_bytes());
        webp(b"VP8L", &body)
    }
    fn webp_extended(w: u32, h: u32) -> Vec<u8> {
        let mut body = vec![0x10, 0, 0, 0];
        body.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        body.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        webp(b"VP8X", &body)
    }

    /// Every supported format states its size in the header, and an image that would decode
    /// to gigabytes is not an inline image, whatever its byte count.
    #[test]
    fn sniff_image_refuses_huge_dimensions() {
        assert_eq!(image_dimensions(&png(640, 480)), Some((640, 480)));
        assert_eq!(image_dimensions(&gif(320, 200)), Some((320, 200)));
        assert_eq!(image_dimensions(&jpeg(4032, 3024)), Some((4032, 3024)));
        assert_eq!(image_dimensions(&webp_lossy(1920, 1080)), Some((1920, 1080)));
        assert_eq!(image_dimensions(&webp_lossless(1, 16384)), Some((1, 16384)));
        assert_eq!(image_dimensions(&webp_extended(8192, 8192)), Some((8192, 8192)));
        // Cut short or malformed: no size, so not previewable.
        assert_eq!(image_dimensions(&png(640, 480)[..20]), None);
        assert_eq!(image_dimensions(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIDAT\0\0\0\x01\0\0\0\x01"), None);
        assert_eq!(image_dimensions(&jpeg(10, 10)[..30]), None, "cut inside a segment");
        assert_eq!(image_dimensions(&[0xFF, 0xD8, 0xFF, 0xD9]), None, "EOI before any frame");
        assert_eq!(image_dimensions(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x01, 0xFF]), None, "segment length < 2");
        assert_eq!(image_dimensions(&webp(b"ALPH", &[0; 8])), None);
        assert_eq!(image_dimensions(b"GIF89a\x40\x01"), None);

        // Within the caps (8192 on a side, 8192² pixels).
        assert_eq!(sniff_image(&png(8192, 8192)), Some("image/png"));
        assert_eq!(sniff_image(&jpeg(8192, 100)), Some("image/jpeg"));
        assert_eq!(sniff_image(&gif(65535, 1)), None, "a side over the cap");
        assert_eq!(sniff_image(&png(20000, 20000)), None, "1.6 GB decoded");
        assert_eq!(sniff_image(&png(8193, 1)), None);
        assert_eq!(sniff_image(&png(1, 8193)), None);
        assert_eq!(sniff_image(&png(0, 100)), None, "nothing to show");
        assert_eq!(sniff_image(&png(u32::MAX, u32::MAX)), None);
        assert_eq!(sniff_image(&jpeg(0xFFFF, 0xFFFF)), None);
        assert_eq!(sniff_image(&webp_lossy(16383, 16383)), None);
        assert_eq!(sniff_image(&webp_lossless(16384, 16384)), None);
        assert_eq!(sniff_image(&webp_extended(1 << 24, 1)), None);
        assert_eq!(sniff_image(&webp_extended(8192, 8192)), Some("image/webp"));
        assert_eq!(sniff_image(&webp_lossless(4000, 3000)), Some("image/webp"));
        assert_eq!(sniff_image(&gif(8192, 8192)), Some("image/gif"));
    }

    #[test]
    fn mime_and_sniffing() {
        assert_eq!(mime_for_name("IMG_1.JPG"), "image/jpeg");
        assert_eq!(mime_for_name("noext"), "application/octet-stream");
        assert!(valid_mime("image/png") && !valid_mime("image png") && !valid_mime("x"));
        assert_eq!(sniff_image(&png(640, 480)), Some("image/png"));
        assert_eq!(sniff_image(b"\x89PNG\r\n\x1a\nrest"), None, "no IHDR: nothing could decode it");
        assert_eq!(sniff_image(b"<svg xmlns="), None);
        assert_eq!(sniff_audio(b"ID3\x04\0"), Some("audio/mpeg"));
        assert_eq!(sniff_audio(&[0xFF, 0xFB, 0x90, 0x00]), Some("audio/mpeg"));
        assert_eq!(sniff_audio(&[0xFF, 0xF1, 0x50, 0x80]), Some("audio/aac"));
        assert_eq!(sniff_audio(b"RIFF\0\0\0\0WAVEfmt "), Some("audio/wav"));
        assert_eq!(sniff_audio(b"RIFF\0\0\0\0WEBPVP8 "), None);
        assert_eq!(sniff_audio(b"\0\0\0\x20ftypM4A \0"), Some("audio/mp4"));
        assert_eq!(sniff_audio(b"\0\0\0\x20ftypisom\0"), None, "mp4 video");
        assert_eq!(sniff_audio(b"OggS\0\x02"), Some("audio/ogg"));
        assert_eq!(sniff_audio(b"fLaC\0"), Some("audio/flac"));
        assert_eq!(sniff_audio(&[0xFF, 0xD8, 0xFF, 0xE0]), None, "jpeg");
        assert_eq!(sniff_audio(b"%PDF-1.7"), None);
        assert!(openable_name("Q3 report.PDF") && openable_name("pod-call.mp3"));
        for bad in ["Installer.app", "run.command", "x.sh", "setup.pkg", "a.dmg", "Makefile", "a.webloc", "a.zip", ".pdf"] {
            assert!(!openable_name(bad), "{bad}");
        }
        // Macro-capable office formats and third-party-parsed containers aren't handed to
        // the OS (SPEC §8.8); they can still be saved.
        for bad in ["budget.xlsx", "memo.docx", "deck.pptx", "notes.odt", "a.rtf", "book.epub", "a.heic", "a.tiff", "a.mkv", "a.webm", "a.ogg", "a.opus"] {
            assert!(!openable_name(bad), "{bad}");
        }
        assert!(sniff_pdf(b"%PDF-1.7\n") && !sniff_pdf(b" %PDF-1.7") && !sniff_pdf(b"%PD"));
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1_234_567), "1.2 MB");
        assert_eq!(human_size(340_000), "340 KB");
    }
}
