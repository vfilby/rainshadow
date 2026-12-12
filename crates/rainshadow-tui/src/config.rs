//! TUI-only settings, kept in `<data-dir>/tui.conf` (plain `key = value` lines, edited by
//! hand or with `/set`), plus a tiny state file (`tui-state`) remembering the last open
//! buffer. Nothing here is shared with the desktop app or the core.

use std::path::{Path, PathBuf};

use rainshadow_core::atrest::{self, DataKey};

pub const CONF_FILE: &str = "tui.conf";
pub const STATE_FILE: &str = "tui-state";

/// Where thread replies show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Threads {
    /// Replies live in the thread panel; the channel shows `[N replies ▸]` on the root.
    Panel,
    /// Replies also show inline in the channel, under a `↳` quote of their parent.
    Inline,
}

impl Threads {
    fn parse(s: &str) -> Option<Threads> {
        Some(match s {
            "panel" | "split" => Threads::Panel,
            "inline" => Threads::Inline,
            _ => return None,
        })
    }
    fn as_str(self) -> &'static str {
        match self {
            Threads::Panel => "panel",
            Threads::Inline => "inline",
        }
    }
}

/// What to do when a line mentions me.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bell {
    /// Terminal bell (tmux shows it as a window flag) and a flash in the title bar.
    Both,
    Audible,
    Visual,
    Off,
}

impl Bell {
    fn parse(s: &str) -> Option<Bell> {
        Some(match s {
            "both" | "on" | "yes" | "true" => Bell::Both,
            "audible" | "bell" => Bell::Audible,
            "visual" | "flash" => Bell::Visual,
            "off" | "no" | "false" | "none" => Bell::Off,
            _ => return None,
        })
    }
    fn as_str(self) -> &'static str {
        match self {
            Bell::Both => "both",
            Bell::Audible => "audible",
            Bell::Visual => "visual",
            Bell::Off => "off",
        }
    }
    pub fn audible(self) -> bool {
        matches!(self, Bell::Both | Bell::Audible)
    }
    pub fn visual(self) -> bool {
        matches!(self, Bell::Both | Bell::Visual)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TuiConfig {
    /// strftime format for the time column (`%H:%M`, `%H:%M:%S`, `%I:%M%p`, …).
    pub timestamp: String,
    /// Width of the right-aligned nick column.
    pub nick_width: usize,
    /// Mouse: click buffers/nicks/msgids, wheel scrolls. Off restores terminal selection.
    pub mouse: bool,
    pub bell: Bell,
    /// Show the dimmed msgid column (F2 / `/ids` toggles for the session).
    pub ids: bool,
    /// Lines loaded per buffer at startup; older ones page in with PgUp at the top.
    pub history: usize,
    pub threads: Threads,
    /// Dev mode (`/dev on|off`, SPEC §10.1): group IDs and epochs in the title bar.
    pub dev: bool,
    /// Runs: a message from the same sender moments after their last leaves the nick
    /// column blank (weechat's `prefix_same_nick`).
    pub runs: bool,
    /// Colours for a light terminal background (the light nick ramp and roles).
    pub light: bool,
    /// Open catch-up at start when something is for me (else the last buffer).
    pub catchup: bool,
    /// Paths of saved files are terminal hyperlinks (OSC 8, ⌘-click to open).
    pub links: bool,
}

impl Default for TuiConfig {
    fn default() -> Self {
        TuiConfig {
            timestamp: "%H:%M".into(),
            nick_width: 12,
            mouse: true,
            bell: Bell::Both,
            ids: true,
            history: 500,
            threads: Threads::Panel,
            dev: false,
            runs: false,
            light: false,
            catchup: true,
            links: true,
        }
    }
}

/// `(key, description)` for `/set` listings and help.
pub const KEYS: &[(&str, &str)] = &[
    ("timestamp", "time column format, strftime (e.g. %H:%M:%S)"),
    ("nick_width", "nick column width, 6..=32"),
    ("mouse", "on | off (off restores normal terminal text selection)"),
    ("bell", "both | audible | visual | off, on mentions"),
    ("ids", "on | off, the msgid column"),
    ("history", "lines loaded per buffer at startup, 50..=5000"),
    ("threads", "panel | inline: replies only in the thread panel, or also inline"),
    ("dev", "on | off, dev mode: group IDs and epochs in the title bar; /dev prints the network's IDs"),
    ("runs", "on | off, blank nick column when the same person goes on talking"),
    ("theme", "dark | light, the colours for your terminal's background"),
    ("catchup", "on | off, open catch-up at start when something is for you"),
    ("links", "on | off, saved files' paths as terminal links (OSC 8; off if your terminal prints junk)"),
];

fn parse_bool(v: &str) -> Option<bool> {
    match v {
        "on" | "yes" | "true" | "1" => Some(true),
        "off" | "no" | "false" | "0" => Some(false),
        _ => None,
    }
}

/// A strftime format jiff can render without erroring, checked before a format is ever
/// used so `/set timestamp` refuses a bad one instead of the time column showing `--:--`.
pub fn valid_time_format(f: &str) -> bool {
    use jiff::{Timestamp, tz::TimeZone};
    !f.is_empty()
        && f.chars().count() <= 32
        && jiff::fmt::strtime::format(f, &Timestamp::UNIX_EPOCH.to_zoned_datetime(TimeZone::UTC)).is_ok()
}

impl TuiConfig {
    /// Set one key from user text. Returns the normalized value for confirmation.
    pub fn set(&mut self, key: &str, value: &str) -> Result<String, String> {
        let v = value.trim();
        let bad = || format!("bad value {v:?} for {key}: {}", describe(key));
        match key {
            "timestamp" | "time" => {
                if !valid_time_format(v) {
                    return Err(bad());
                }
                self.timestamp = v.to_string();
            }
            "nick_width" | "nickwidth" => match v.parse::<usize>() {
                Ok(n) if (6..=32).contains(&n) => self.nick_width = n,
                _ => return Err(bad()),
            },
            "mouse" => self.mouse = parse_bool(v).ok_or_else(bad)?,
            "bell" => self.bell = Bell::parse(v).ok_or_else(bad)?,
            "ids" => self.ids = parse_bool(v).ok_or_else(bad)?,
            "history" => match v.parse::<usize>() {
                Ok(n) if (50..=5000).contains(&n) => self.history = n,
                _ => return Err(bad()),
            },
            "threads" => self.threads = Threads::parse(v).ok_or_else(bad)?,
            "dev" => self.dev = parse_bool(v).ok_or_else(bad)?,
            "runs" => self.runs = parse_bool(v).ok_or_else(bad)?,
            "catchup" => self.catchup = parse_bool(v).ok_or_else(bad)?,
            "links" => self.links = parse_bool(v).ok_or_else(bad)?,
            "theme" => {
                self.light = match v {
                    "dark" => false,
                    "light" => true,
                    _ => return Err(bad()),
                }
            }
            _ => return Err(format!("unknown setting {key:?}; /set lists them")),
        }
        Ok(self.get(key).unwrap_or_default())
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let onoff = |b: bool| if b { "on" } else { "off" }.to_string();
        Some(match key {
            "timestamp" | "time" => self.timestamp.clone(),
            "nick_width" | "nickwidth" => self.nick_width.to_string(),
            "mouse" => onoff(self.mouse),
            "bell" => self.bell.as_str().into(),
            "ids" => onoff(self.ids),
            "history" => self.history.to_string(),
            "threads" => self.threads.as_str().into(),
            "dev" => onoff(self.dev),
            "runs" => onoff(self.runs),
            "catchup" => onoff(self.catchup),
            "links" => onoff(self.links),
            "theme" => if self.light { "light" } else { "dark" }.into(),
            _ => return None,
        })
    }

    /// Parse a config file's text. Bad lines are skipped and reported.
    pub fn parse(text: &str) -> (TuiConfig, Vec<String>) {
        let mut c = TuiConfig::default();
        let mut warnings = vec![];
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match line.split_once('=') {
                Some((k, v)) => {
                    if let Err(e) = c.set(k.trim(), v) {
                        warnings.push(format!("{CONF_FILE} line {}: {e}", n + 1));
                    }
                }
                None => warnings.push(format!("{CONF_FILE} line {}: expected key = value", n + 1)),
            }
        }
        (c, warnings)
    }

    pub fn render(&self) -> String {
        let mut s = String::from("# rainshadow TUI settings. Edit here or use /set <key> <value> in the client.\n");
        for (k, d) in KEYS {
            s.push_str(&format!("# {d}\n{k} = {}\n", self.get(k).unwrap_or_default()));
        }
        s
    }
}

pub fn describe(key: &str) -> &'static str {
    KEYS.iter().find(|(k, _)| *k == key).map(|(_, d)| *d).unwrap_or("")
}

/// Where settings live; `None` (the fake backend without `--data-dir`) keeps them in memory.
/// `tui-state` names a buffer (channel name, network id), so it is encrypted with the data
/// key when the data dir is (SPEC §9.1); `tui.conf` holds only display settings and isn't.
#[derive(Clone, Debug, Default)]
pub struct Store {
    dir: Option<PathBuf>,
    key: Option<DataKey>,
}

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Store {
        Store { dir, key: None }
    }

    /// Settings for an encrypted data dir.
    pub fn with_key(mut self, key: Option<DataKey>) -> Store {
        self.key = key;
        self
    }

    /// The data dir is encrypted at rest (we were given its key).
    pub fn encrypted(&self) -> bool {
        self.key.is_some()
    }

    /// Where the data lives, for people to read.
    pub fn dir_text(&self) -> String {
        self.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "memory (nothing is saved)".into())
    }

    pub fn conf_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(CONF_FILE))
    }

    /// Load settings (defaults if the file doesn't exist yet) plus any warnings to show.
    pub fn load(&self) -> (TuiConfig, Vec<String>) {
        match self.conf_path().map(std::fs::read_to_string) {
            Some(Ok(t)) => TuiConfig::parse(&t),
            _ => (TuiConfig::default(), vec![]),
        }
    }

    pub fn save(&self, c: &TuiConfig) -> std::io::Result<()> {
        match self.conf_path() {
            Some(p) => write_private(&p, &c.render()),
            None => Ok(()),
        }
    }

    pub fn last_buffer(&self) -> Option<String> {
        let dir = self.dir.as_ref()?;
        let b = atrest::read_file(dir, STATE_FILE, self.key.as_ref()).ok()??;
        String::from_utf8_lossy(&b)
            .lines()
            .find_map(|l| l.strip_prefix("last_buffer = "))
            .map(str::to_string)
    }

    pub fn save_last_buffer(&self, key: &str) {
        if let Some(d) = &self.dir {
            let text = format!("last_buffer = {key}\n");
            let _ = atrest::write_file(d, STATE_FILE, self.key.as_ref(), text.as_bytes());
        }
    }
}

/// The data dir holds key material, so keep our files owner-only like the core does.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(text.as_bytes())?;
    }
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_validation() {
        let mut c = TuiConfig::default();
        assert_eq!(c.set("timestamp", "%H:%M:%S"), Ok("%H:%M:%S".into()));
        assert!(c.set("timestamp", "%J bogus").is_err());
        assert!(c.set("nick_width", "3").is_err());
        assert_eq!(c.set("nick_width", "16"), Ok("16".into()));
        assert_eq!(c.set("mouse", "off"), Ok("off".into()));
        assert_eq!(c.set("bell", "visual"), Ok("visual".into()));
        assert_eq!(c.set("dev", "on"), Ok("on".into()));
        assert_eq!(c.set("runs", "on"), Ok("on".into()));
        assert_eq!(c.set("links", "off"), Ok("off".into()));
        assert_eq!(c.set("theme", "light"), Ok("light".into()));
        assert!(c.set("theme", "sepia").is_err());
        assert!(c.set("bell", "loud").is_err());
        assert!(c.set("colour", "red").is_err());
        let (back, warn) = TuiConfig::parse(&c.render());
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(back, c);
    }

    #[test]
    fn bad_lines_are_reported_not_fatal() {
        let (c, warn) = TuiConfig::parse("nick_width = 99\nmouse = off\njunk\n# comment\n");
        assert_eq!(warn.len(), 2, "{warn:?}");
        assert!(!c.mouse);
        assert_eq!(c.nick_width, 12);
    }

    #[test]
    fn files_are_private_and_last_buffer_persists() {
        let dir = std::env::temp_dir().join(format!("rainshadow-tui-conf-{}", std::process::id()));
        let s = Store::new(Some(dir.clone()));
        let mut c = TuiConfig::default();
        c.set("ids", "off").unwrap();
        s.save(&c).unwrap();
        assert_eq!(s.load().0, c);
        s.save_last_buffer("chan:abcd:#general");
        assert_eq!(s.last_buffer().as_deref(), Some("chan:abcd:#general"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(dir.join(CONF_FILE)).unwrap().permissions().mode();
            assert_eq!(m & 0o077, 0);
        }
        let _ = std::fs::remove_dir_all(dir);
        // No data dir: in memory only, nothing persisted.
        let mem = Store::new(None);
        mem.save_last_buffer("status");
        assert_eq!(mem.last_buffer(), None);
    }

    #[test]
    fn last_buffer_is_encrypted_with_the_data_key() {
        let dir = std::env::temp_dir().join(format!("rainshadow-tui-enc-{}", std::process::id()));
        let key = atrest::random_key_for_tests();
        let s = Store::new(Some(dir.clone())).with_key(Some(key.clone()));
        s.save_last_buffer("chan:abcd:#secretplans");
        let raw = std::fs::read(dir.join(STATE_FILE)).unwrap();
        assert!(atrest::is_encrypted(&raw));
        assert!(!String::from_utf8_lossy(&raw).contains("secretplans"));
        assert_eq!(s.last_buffer().as_deref(), Some("chan:abcd:#secretplans"));
        // Without (or with another) key it's simply forgotten, not an error.
        assert_eq!(Store::new(Some(dir.clone())).last_buffer(), None);
        let other = Store::new(Some(dir.clone())).with_key(Some(atrest::random_key_for_tests()));
        assert_eq!(other.last_buffer(), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
