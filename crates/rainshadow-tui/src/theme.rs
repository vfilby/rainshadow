//! Colours (identity proposal, `docs/design/proposals/identity/tokens.css`): the 12-slot nick
//! ramp and four semantic roles, shared with the desktop app.
//!
//! - alpenglow: "you" (mentions, for-you counts, the new-messages line, focus)
//! - rain: the server's weather (offline, queued, the status buffer)
//! - sage: ok / reachable / compared
//! - red rock: failed for good, and nothing else
//!
//! With `COLORTERM=truecolor` (or `24bit`) the exact hex values go out; otherwise the nearest
//! xterm-256 entry. `/set theme light` switches to the light ramp for light terminals.

use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::style::Color;

static TRUECOLOR: AtomicBool = AtomicBool::new(false);
static LIGHT: AtomicBool = AtomicBool::new(false);

/// Read `COLORTERM` once at startup.
pub fn init_from_env() {
    let tc = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
    TRUECOLOR.store(tc, Ordering::Relaxed);
}

pub fn set_light(light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
}

fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// Nick ramp, dark terminals (OKLCH L .80, C .085). Slot order matches the old ANSI palette.
pub const NICK_DARK: [u32; 12] = [
    0x78cdda, 0x98cd9f, 0xd5bb7d, 0xd8acdf, 0xf0a99f, 0xb8c687, 0x89c6ee, 0xa0bef5, 0xe9a7c3, 0x7ed0be, 0xe8b187,
    0xbcb5f1,
];
/// Nick ramp, light terminals (L .50, C .105).
pub const NICK_LIGHT: [u32; 12] = [
    0x006c7b, 0x33733f, 0x7c5f00, 0x7f4d87, 0x964940, 0x5e6b18, 0x116b98, 0x41629f, 0x8f4869, 0x006f5e, 0x8f521b,
    0x63579b,
];

/// Semantic roles: `(dark hex, dark xterm-256, light hex)`. The dark 256 codes are the
/// proposal's (alpenglow 216, rain 146, red rock 204); the rest are computed.
const ALPENGLOW: (u32, Option<u8>, u32) = (0xf4a988, Some(216), 0xa8481e);
const RAIN: (u32, Option<u8>, u32) = (0xa2b0d8, Some(146), 0x4f5990);
const SAGE: (u32, Option<u8>, u32) = (0x9ecba6, None, 0x376742);
const RED_ROCK: (u32, Option<u8>, u32) = (0xf56b76, Some(204), 0xb3222e);
/// Text that carries information but isn't the point (`--fg-muted`).
const MUTED: (u32, Option<u8>, u32) = (0x939089, None, 0x67625a);

fn rgb(hex: u32) -> (u8, u8, u8) {
    ((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The xterm-256 entry closest to `hex` (6×6×6 cube or the grey ramp; 0–15 vary by terminal).
pub fn nearest_256(hex: u32) -> u8 {
    nearest_256_except(hex, &[])
}

/// Like [`nearest_256`], skipping `taken` codes.
fn nearest_256_except(hex: u32, taken: &[u8]) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let (r, g, b) = rgb(hex);
    let d = |a: (u8, u8, u8)| {
        let f = |x: u8, y: u8| (x as i32 - y as i32).pow(2);
        // Weighted for the eye (green counts most).
        2 * f(a.0, r) + 4 * f(a.1, g) + 3 * f(a.2, b)
    };
    let mut best = (i32::MAX, 16u8);
    for (ri, rv) in LEVELS.iter().enumerate() {
        for (gi, gv) in LEVELS.iter().enumerate() {
            for (bi, bv) in LEVELS.iter().enumerate() {
                let dist = d((*rv, *gv, *bv));
                let code = 16 + 36 * ri as u8 + 6 * gi as u8 + bi as u8;
                if dist < best.0 && !taken.contains(&code) {
                    best = (dist, code);
                }
            }
        }
    }
    for i in 0..24u8 {
        let v = 8 + 10 * i;
        let dist = d((v, v, v));
        if dist < best.0 && !taken.contains(&(232 + i)) {
            best = (dist, 232 + i);
        }
    }
    best.1
}

fn color(hex: u32, fixed: Option<u8>) -> Color {
    color_in(hex, fixed, TRUECOLOR.load(Ordering::Relaxed))
}

fn color_in(hex: u32, fixed: Option<u8>, truecolor: bool) -> Color {
    if truecolor {
        let (r, g, b) = rgb(hex);
        Color::Rgb(r, g, b)
    } else {
        Color::Indexed(fixed.unwrap_or_else(|| nearest_256(hex)))
    }
}

fn role(r: (u32, Option<u8>, u32)) -> Color {
    if light() { color(r.2, None) } else { color(r.0, r.1) }
}

/// Alpenglow: you (mentions, for-you counts, the new-messages line, focus).
pub fn accent() -> Color {
    role(ALPENGLOW)
}
/// Rain: the server's weather (offline, queued, the status buffer).
pub fn rain() -> Color {
    role(RAIN)
}
/// Sage: ok, reachable, compared.
pub fn sage() -> Color {
    role(SAGE)
}
/// Red rock: failed for good.
pub fn danger() -> Color {
    role(RED_ROCK)
}
/// Secondary information text.
pub fn muted() -> Color {
    role(MUTED)
}

/// The ramp in xterm-256: each slot's nearest entry not already taken by an earlier slot,
/// so the 12 stay 12 (the cube is coarse and the ramp is all one lightness).
pub fn ramp_256(ramp: &[u32; 12]) -> [u8; 12] {
    let mut out = [0u8; 12];
    for (i, hex) in ramp.iter().enumerate() {
        out[i] = nearest_256_except(*hex, &out[..i]);
    }
    out
}

/// Ramp slot `i` (0..12).
pub fn nick_slot(i: usize) -> Color {
    static DARK: std::sync::OnceLock<[u8; 12]> = std::sync::OnceLock::new();
    static LIGHT: std::sync::OnceLock<[u8; 12]> = std::sync::OnceLock::new();
    let (hex, fixed) = if light() {
        (NICK_LIGHT[i % 12], LIGHT.get_or_init(|| ramp_256(&NICK_LIGHT))[i % 12])
    } else {
        (NICK_DARK[i % 12], DARK.get_or_init(|| ramp_256(&NICK_DARK))[i % 12])
    };
    color(hex, Some(fixed))
}

/// FNV-1a over the lowercase nick, mod 12: the same slot as the desktop app.
pub fn nick_index(nick: &str) -> usize {
    let mut h: u32 = 0x811c9dc5;
    for b in nick.to_lowercase().bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    (h as usize) % 12
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_matches_the_proposal_codes() {
        assert_eq!(nearest_256(0xf4a988), 216);
        assert_eq!(nearest_256(0xa2b0d8), 146);
        assert_eq!(nearest_256(0xf56b76), 204);
        assert_eq!(nearest_256(0x000000), 16);
        assert_eq!(nearest_256(0xffffff), 231);
        // Twelve slots stay twelve colours in 256-colour terminals, dark and light.
        for ramp in [&NICK_DARK, &NICK_LIGHT] {
            let codes: std::collections::BTreeSet<u8> = ramp_256(ramp).into_iter().collect();
            assert_eq!(codes.len(), 12, "{codes:?}");
        }
        assert_eq!(ramp_256(&NICK_DARK)[0], nearest_256(NICK_DARK[0]));
    }

    #[test]
    fn truecolor_sends_the_hex() {
        assert_eq!(color_in(NICK_DARK[10], None, true), Color::Rgb(0xe8, 0xb1, 0x87));
        assert_eq!(color_in(ALPENGLOW.0, ALPENGLOW.1, true), Color::Rgb(0xf4, 0xa9, 0x88));
        assert_eq!(color_in(ALPENGLOW.0, ALPENGLOW.1, false), Color::Indexed(216));
        assert_eq!(color_in(RAIN.0, RAIN.1, false), Color::Indexed(146));
        assert_eq!(color_in(RED_ROCK.0, RED_ROCK.1, false), Color::Indexed(204));
    }

    #[test]
    fn hash_slots_are_stable() {
        // Same FNV-1a as format.ts nickColorIndex.
        assert_eq!(nick_index("Tahlequah"), nick_index("tahlequah"));
        assert_eq!(nick_index(""), (0x811c9dc5u32 as usize) % 12);
    }
}
