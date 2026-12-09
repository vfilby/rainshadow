//! GUI-only settings (GUI.md §8 "Not core"): theme, font, notifications, msgids, nicklist.
//! Stored as JSON in the app config dir (`~/Library/Application Support/co.filby.rookery/`),
//! separate from the core data dir. Unknown or missing fields fall back to defaults, so
//! older and newer files both load.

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct SettingsDto {
    pub theme: ThemeDto,
    /// Message-pane font size in px.
    pub font_size: u32,
    /// Monospace message pane (IRC look) instead of the proportional UI font.
    pub monospace: bool,
    /// Native notifications for mentions and queries.
    pub notifications: bool,
    /// Include the message text in notifications (off = "nick in #chan" only).
    pub notification_body: bool,
    pub show_msgids: bool,
    pub nicklist_visible: bool,
    /// Mailbox poll interval in ms (applied live). `ROOKERY_POLL_MS` overrides it at launch.
    pub poll_ms: u64,
}

pub const MIN_POLL_MS: u64 = 250;

impl Default for SettingsDto {
    fn default() -> Self {
        SettingsDto {
            theme: ThemeDto::System,
            font_size: 13,
            monospace: true,
            notifications: true,
            notification_body: true,
            show_msgids: false,
            nicklist_visible: true,
            poll_ms: 2000,
        }
    }
}

pub const FILE_NAME: &str = "settings.json";

pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Load settings; a missing or unreadable file gives the defaults.
pub fn load(dir: &Path) -> SettingsDto {
    std::fs::read(path_in(dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Save atomically (write a temp file, then rename).
pub fn save(dir: &Path, s: &SettingsDto) -> Result<(), ErrorDto> {
    let io = |e: std::io::Error| ErrorDto { kind: "storage".into(), message: format!("saving settings: {e}") };
    std::fs::create_dir_all(dir).map_err(io)?;
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    let body = serde_json::to_vec_pretty(s).map_err(|e| ErrorDto::invalid(e.to_string()))?;
    std::fs::write(&tmp, body).map_err(io)?;
    std::fs::rename(&tmp, path_in(dir)).map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), SettingsDto::default());
        let s = SettingsDto { theme: ThemeDto::Light, font_size: 15, show_msgids: true, ..Default::default() };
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

    #[test]
    fn corrupt_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path_in(dir.path()), b"not json").unwrap();
        assert_eq!(load(dir.path()), SettingsDto::default());
    }
}
