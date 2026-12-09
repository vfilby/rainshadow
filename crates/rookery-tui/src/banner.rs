//! The raven. Shown in the status buffer on startup.

/// Half-block rendering of the raven silhouette in `assets/raven.svg` (44 columns; each
/// cell is two pixels). Regenerate from the SVG rather than editing by hand.
pub const RAVEN: &[&str] = &[
    "                      ▄▄████████▄▄▄",
    "                     ████████▄████████▄▄",
    "                    █████████████████▀▀▀▀▀",
    "                   ▄████████████",
    "                   █████████████",
    "                  ██████████████",
    "                ▄███████████████",
    "               ▄████████████████",
    "             ▄█████████████████▀",
    "            ██████████████████▀",
    "          ▄████████████████▀",
    "        ▄██████▀▀▀▀    █  █",
    "       ▄█████▄▄▄▄▄▄▄▄▄▄█▄▄█▄▄▄▄▄▄██████▀▀▀▀▀▀▀",
    "  ▀▀▀█████▀▀▀▀▀",
    "     ▀▀▀▀",
];

pub const TITLE: &str = "r o o k e r y";
pub const TAGLINE: &str = "dead drops for the flock · MLS + X-Wing (post-quantum) · no IDs on the server";

/// Banner lines (raven, title, version, tagline, hint).
pub fn banner_lines() -> Vec<String> {
    let mut v: Vec<String> = RAVEN.iter().map(|s| s.to_string()).collect();
    v.push(String::new());
    v.push(format!("   {TITLE}   v{}", env!("CARGO_PKG_VERSION")));
    v.push(format!("   {TAGLINE}"));
    v.push(String::new());
    v.push("   /help for commands · /server add <url> <token> · /network create <name> <nick>".into());
    v
}
