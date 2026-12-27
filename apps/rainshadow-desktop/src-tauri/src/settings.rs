//! GUI-only settings (GUI.md §8 "Not core"): theme, font, notifications, msgids, nicklist,
//! dev mode, message layout, Catch-up on launch, network colours.
//! Stored as JSON in the app config dir (`~/Library/Application Support/com.eff3.rainshadow/`),
//! separate from the core data dir. Unknown or missing fields fall back to defaults, so
//! older and newer files both load.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::dto::ErrorDto;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ThemeDto {
    #[default]
    System,
    Dark,
    Light,
}

/// How much a native notification reveals. Notifications can show on a locked screen and
/// are mirrored to other devices, so the default keeps message text out of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NotificationDetail {
    /// Title "nick in #chan", body = message text.
    NameAndText,
    /// Title "nick in #chan", no body.
    #[default]
    NameOnly,
    /// Title "rainshadow", body "new message": no names, no text.
    Hidden,
}

/// How messages are laid out (REDESIGN §3): **Letter** (runs under one name + time, a 66ch
/// measure) or **Log** (one IRC line per message). Global, with a per-buffer override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    #[default]
    Letter,
    Log,
}

/// What the app opens on launch (REDESIGN §0 "Catch-up on launch").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CatchUpOnLaunch {
    /// Catch-up only when something is "for you", else the last buffer.
    #[default]
    WhenForYou,
    Always,
    /// Always the last buffer.
    Never,
}

/// The face message text and the composer use. The rest of the UI keeps the system font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MessageFont {
    /// The proportional UI font.
    System,
    /// The display serif (New York, Palatino, Georgia, …).
    Serif,
    /// The IRC look.
    #[default]
    Monospace,
    /// A family installed on this computer, named in `custom_font`.
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct SettingsDto {
    pub theme: ThemeDto,
    /// Message-pane font size in px (10..=24). Letter layout reads 1.5 px larger.
    pub font_size: u32,
    /// The face for message text (see [`MessageFont`]). Replaces `monospace: bool`, which
    /// older files carry and `load` migrates.
    pub message_font: MessageFont,
    /// The family name used when `message_font` is `Custom`: letters, digits, spaces, `-`,
    /// `_` and `.`, at most 64 characters. Empty falls back to the system font.
    pub custom_font: String,
    /// Whole-window text size in percent (80..=200, steps of 10): webview zoom, so every
    /// panel scales. ⌘= / ⌘- and View › Zoom step it.
    pub ui_scale: u32,
    /// Native notifications for mentions and queries.
    pub notifications: bool,
    /// What notifications reveal (see [`NotificationDetail`]).
    pub notification_detail: NotificationDetail,
    /// Nick column width in characters (6..=24), like the TUI's `nick_width`. Set by
    /// dragging the grip after the nick column in a Log-layout pane.
    pub nick_width: u32,
    /// Sidebar width in px (180..=480). Set by dragging the divider after it.
    pub sidebar_width: u32,
    /// Thread column width in px (320..=900). Set by dragging the divider before it.
    pub thread_width: u32,
    pub show_msgids: bool,
    pub nicklist_visible: bool,
    /// Show thread replies in the channel too (old behaviour). Off: replies live only in
    /// the thread panel and the root shows "N replies", like the TUI's `/set threads panel`.
    pub threads_inline: bool,
    /// Mailbox poll interval in ms (applied live). `RAINSHADOW_POLL_MS` overrides it at launch.
    pub poll_ms: u64,
    /// Sidebar channel groups the user folded, as `<network id>/<group>`.
    pub collapsed_groups: Vec<String>,
    /// Developer mode (SPEC §10.1): a Dev panel with IDs, epochs and mailboxes, and
    /// fingerprints in the nick list. Display only.
    pub dev_mode: bool,
    /// Message layout everywhere unless a buffer overrides it (⌘⇧D, Settings).
    pub density: Density,
    /// Per-buffer layout overrides, keyed by `bufferKey()` (`chan:<net>:<id>`, `query:…`).
    pub density_overrides: BTreeMap<String, Density>,
    /// Open Catch-up on launch (see [`CatchUpOnLaunch`]).
    pub catch_up_on_launch: CatchUpOnLaunch,
    /// The right column's Who can read panel is open (⌘⇧L). Closed by default; replaces
    /// `nicklist_visible`, which older files have set to true.
    pub who_can_read_visible: bool,
    /// Local colour per network: network id (32 hex) → palette slot. Picked on this Mac,
    /// never sent anywhere; networks without an entry get a slot from their id.
    pub network_colours: BTreeMap<String, u32>,
    /// Look for a newer release on GitHub at launch and every few hours (update.rs). The
    /// only request rainshadow makes that isn't to your servers.
    pub check_updates: bool,
    /// Show what bots say they are doing ("orcabot is thinking…") above the composer
    /// (SPEC §8.13). Off: their activity lines are ignored here.
    pub show_bot_activity: bool,
    /// Core data dir chosen in the app (None = the default shared with the TUI).
    /// `RAINSHADOW_DATA_DIR` overrides it.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<String>,
}

pub const MIN_POLL_MS: u64 = 250;
pub const FONT_SIZE: std::ops::RangeInclusive<u32> = 10..=24;
/// Text size in percent. Zoom In / Out step by [`UI_SCALE_STEP`].
pub const UI_SCALE: std::ops::RangeInclusive<u32> = 80..=200;
pub const UI_SCALE_STEP: u32 = 10;
pub const CUSTOM_FONT_MAX: usize = 64;
pub const NICK_WIDTH: std::ops::RangeInclusive<u32> = 6..=24;
pub const SIDEBAR_WIDTH: std::ops::RangeInclusive<u32> = 180..=480;
pub const THREAD_WIDTH: std::ops::RangeInclusive<u32> = 320..=900;

impl Default for SettingsDto {
    fn default() -> Self {
        SettingsDto {
            theme: ThemeDto::System,
            font_size: 13,
            message_font: MessageFont::Monospace,
            custom_font: String::new(),
            ui_scale: 100,
            notifications: true,
            notification_detail: NotificationDetail::NameOnly,
            nick_width: 10,
            sidebar_width: 248,
            thread_width: 468,
            show_msgids: false,
            nicklist_visible: true,
            threads_inline: false,
            poll_ms: 2000,
            collapsed_groups: Vec::new(),
            dev_mode: false,
            density: Density::Letter,
            density_overrides: BTreeMap::new(),
            catch_up_on_launch: CatchUpOnLaunch::WhenForYou,
            who_can_read_visible: false,
            network_colours: BTreeMap::new(),
            check_updates: true,
            show_bot_activity: true,
            data_dir: None,
        }
    }
}

pub const FILE_NAME: &str = "settings.json";

pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Load settings; a missing or unreadable file gives the defaults. Files from before
/// `notification_detail` carry `notification_body: bool`; an explicit `true` keeps text in
/// notifications, `false` maps to name-only. Files from before `message_font` carry
/// `monospace: bool`, which maps to Monospace or System.
pub fn load(dir: &Path) -> SettingsDto {
    let Some(v) = std::fs::read(path_in(dir))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    else {
        return SettingsDto::default();
    };
    let mut s: SettingsDto = serde_json::from_value(v.clone()).unwrap_or_default();
    if v.get("notification_detail").is_none()
        && let Some(body) = v.get("notification_body").and_then(|b| b.as_bool())
    {
        s.notification_detail =
            if body { NotificationDetail::NameAndText } else { NotificationDetail::NameOnly };
    }
    if v.get("message_font").is_none()
        && let Some(mono) = v.get("monospace").and_then(|b| b.as_bool())
    {
        s.message_font = if mono { MessageFont::Monospace } else { MessageFont::System };
    }
    s.clamp();
    s
}

impl SettingsDto {
    /// Keep values in range whatever the file or the frontend sent.
    pub fn clamp(&mut self) {
        self.poll_ms = self.poll_ms.max(MIN_POLL_MS);
        self.nick_width = self.nick_width.clamp(*NICK_WIDTH.start(), *NICK_WIDTH.end());
        self.sidebar_width = self.sidebar_width.clamp(*SIDEBAR_WIDTH.start(), *SIDEBAR_WIDTH.end());
        self.thread_width = self.thread_width.clamp(*THREAD_WIDTH.start(), *THREAD_WIDTH.end());
        self.font_size = self.font_size.clamp(*FONT_SIZE.start(), *FONT_SIZE.end());
        self.ui_scale = self.ui_scale.clamp(*UI_SCALE.start(), *UI_SCALE.end());
        self.custom_font = clean_font_name(&self.custom_font);
    }
}

/// A font family name as the webview may receive it: letters, digits, spaces, `-`, `_` and
/// `.`, single-spaced, trimmed, at most [`CUSTOM_FONT_MAX`] characters. Anything else (quotes,
/// semicolons, braces) is dropped, so the name can go into a CSS custom property as is.
pub fn clean_font_name(name: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in name.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')) {
            continue;
        }
        if out.chars().count() >= CUSTOM_FONT_MAX {
            break;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    out
}

/// Save atomically (write a temp file, then rename).
pub fn save(dir: &Path, s: &SettingsDto) -> Result<(), ErrorDto> {
    let io = |e: std::io::Error| ErrorDto { kind: "storage".into(), message: format!("saving settings: {e}") };
    private_dir(dir).map_err(io)?;
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    let body = serde_json::to_vec_pretty(s).map_err(|e| ErrorDto::invalid(e.to_string()))?;
    let _ = std::fs::remove_file(&tmp);
    write_private(&tmp, &body).map_err(io)?;
    std::fs::rename(&tmp, path_in(dir)).map_err(io)
}

/// Create `dir` if needed and make it owner-only (0700): it also holds the window-state
/// file, which the window-state plugin writes with default permissions.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Make the app config dir 0700 and every file in it 0600 (best effort). Covers files we
/// don't write ourselves, like the window-state plugin's `.window-state.json`.
pub fn tighten(dir: &Path) {
    if private_dir(dir).is_err() {
        return;
    }
    #[cfg(unix)]
    if let Ok(rd) = std::fs::read_dir(dir) {
        use std::os::unix::fs::PermissionsExt;
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_file()) {
                let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

/// Write a new file owner-only (0600) from the start.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), SettingsDto::default());
        let s = SettingsDto {
            theme: ThemeDto::Light,
            font_size: 15,
            message_font: MessageFont::Custom,
            custom_font: "Iosevka Aile".into(),
            ui_scale: 120,
            show_msgids: true,
            collapsed_groups: vec!["0a0b/Projects".into()],
            dev_mode: true,
            density: Density::Log,
            density_overrides: [("chan:07:03".to_string(), Density::Letter)].into(),
            catch_up_on_launch: CatchUpOnLaunch::Never,
            who_can_read_visible: true,
            network_colours: [("07".repeat(16), 3)].into(),
            ..Default::default()
        };
        save(dir.path(), &s).unwrap();
        assert_eq!(load(dir.path()), s);
    }

    #[test]
    fn partial_and_unknown_fields_load() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path_in(dir.path()), r#"{"theme":"dark","future_field":1}"#).unwrap();
        let s = load(dir.path());
        assert_eq!(s.theme, ThemeDto::Dark);
        assert_eq!(s.font_size, SettingsDto::default().font_size);
    }

    /// Files from before phase R load with the redesign's defaults: Letter, Catch-up only when
    /// something is for you, right column closed.
    #[test]
    fn redesign_fields_default_for_old_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path_in(dir.path()), r#"{"nicklist_visible":true,"collapsed_groups":["a/b"]}"#).unwrap();
        let s = load(dir.path());
        assert_eq!((s.density, s.catch_up_on_launch), (Density::Letter, CatchUpOnLaunch::WhenForYou));
        assert!(!s.who_can_read_visible && s.density_overrides.is_empty() && s.network_colours.is_empty());
        assert_eq!(s.collapsed_groups, vec!["a/b".to_string()]);
        let json = serde_json::to_value(SettingsDto { density: Density::Log, ..Default::default() }).unwrap();
        assert_eq!((json["density"].as_str(), json["catch_up_on_launch"].as_str()), (Some("log"), Some("when_for_you")));
    }

    #[test]
    fn old_notification_body_migrates() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path_in(dir.path()), r#"{"notification_body":true}"#).unwrap();
        assert_eq!(load(dir.path()).notification_detail, NotificationDetail::NameAndText);
        std::fs::write(path_in(dir.path()), r#"{"notification_body":false}"#).unwrap();
        assert_eq!(load(dir.path()).notification_detail, NotificationDetail::NameOnly);
        std::fs::write(
            path_in(dir.path()),
            r#"{"notification_body":true,"notification_detail":"hidden"}"#,
        )
        .unwrap();
        assert_eq!(load(dir.path()).notification_detail, NotificationDetail::Hidden);
        assert_eq!(SettingsDto::default().notification_detail, NotificationDetail::NameOnly);
    }

    #[test]
    fn values_are_clamped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            path_in(dir.path()),
            r#"{"nick_width":99,"poll_ms":1,"font_size":2,"sidebar_width":10,"thread_width":5000}"#,
        )
        .unwrap();
        let s = load(dir.path());
        assert_eq!((s.nick_width, s.poll_ms, s.font_size), (24, MIN_POLL_MS, 10));
        assert_eq!((s.sidebar_width, s.thread_width), (180, 900));
        std::fs::write(path_in(dir.path()), r#"{"font_size":99,"ui_scale":5}"#).unwrap();
        let s = load(dir.path());
        assert_eq!((s.font_size, s.ui_scale), (24, 80));
        std::fs::write(path_in(dir.path()), r#"{"ui_scale":999,"custom_font":" \"Iosevka\"; } body { x: y "}"#).unwrap();
        let s = load(dir.path());
        assert_eq!((s.ui_scale, s.custom_font.as_str()), (200, "Iosevka body x y"));
    }

    /// `monospace: bool` from before `message_font` maps to Monospace or System; a file that
    /// has both keeps `message_font`.
    #[test]
    fn old_monospace_migrates() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path_in(dir.path()), r#"{"monospace":false}"#).unwrap();
        assert_eq!(load(dir.path()).message_font, MessageFont::System);
        std::fs::write(path_in(dir.path()), r#"{"monospace":true}"#).unwrap();
        assert_eq!(load(dir.path()).message_font, MessageFont::Monospace);
        std::fs::write(path_in(dir.path()), r#"{"monospace":true,"message_font":"serif"}"#).unwrap();
        assert_eq!(load(dir.path()).message_font, MessageFont::Serif);
        let s = load(dir.path());
        assert_eq!((s.ui_scale, s.custom_font.as_str()), (100, ""));
        let json = serde_json::to_value(SettingsDto::default()).unwrap();
        assert_eq!(json["message_font"].as_str(), Some("monospace"));
        assert!(json.get("monospace").is_none());
    }

    #[test]
    fn font_names_are_cleaned() {
        assert_eq!(clean_font_name("  Iosevka   Aile "), "Iosevka Aile");
        assert_eq!(clean_font_name("\"SF Mono\""), "SF Mono");
        assert_eq!(clean_font_name("Noto Sans CJK JP"), "Noto Sans CJK JP");
        assert_eq!(clean_font_name("Fira_Code-Retina.2"), "Fira_Code-Retina.2");
        assert_eq!(clean_font_name("x; } body { color: red"), "x body color red");
        assert_eq!(clean_font_name(""), "");
        assert_eq!(clean_font_name(&"a".repeat(100)).chars().count(), CUSTOM_FONT_MAX);
        assert_eq!(clean_font_name("源ノ角ゴシック"), "源ノ角ゴシック");
    }

    #[cfg(unix)]
    #[test]
    fn saved_privately() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("cfg");
        save(&sub, &SettingsDto::default()).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path_in(&sub)), 0o600);
        assert_eq!(mode(&sub), 0o700);
    }

    #[test]
    fn corrupt_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path_in(dir.path()), b"not json").unwrap();
        assert_eq!(load(dir.path()), SettingsDto::default());
    }
}
