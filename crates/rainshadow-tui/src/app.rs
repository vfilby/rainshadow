//! UI state and command execution. Rendering lives in `ui`; key/mouse handling and event
//! folding are synchronous, anything that talks to the backend is `async` and awaited by
//! the loop.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use rainshadow_core::{
    BufferId, BufferInfo, CatchUp, ChatLine, ClientError, DevMailbox, DevNetworkInfo, Event, ForYouReason, LineKind,
    LineState, Member, MsgId, NetworkId, NetworkInfo, NotifyLevel, SealedFor, ThreadSummary,
};

use crate::backend::Backend;
use crate::banner;
use crate::command::{self, Command};
use crate::config::{self, Store, TuiConfig};
use crate::help;
use crate::palette::{self, Palette};

/// How long `/network leave` waits for the confirming second `/network leave`.
const LEAVE_CONFIRM_MS: u64 = 30_000;
/// How long the title bar flashes after a mention.
pub const FLASH_MS: u64 = 4_000;
/// Rows the mouse wheel scrolls.
const WHEEL_ROWS: usize = 3;
/// Search results shown at most.
const SEARCH_LIMIT: usize = 200;
/// Newest lines per buffer the catch-up view asks for.
const CATCHUP_LINES: usize = 20;

/// How long the "back online" note stays in the status bar.
pub const ONLINE_FLASH_MS: u64 = 3_000;
/// A server out of reach this long gets the full-width banner (before: status bar only).
pub const BANNER_AFTER_MS: u64 = 120_000;
/// Same sender within this long continues a run.
pub const RUN_MS: u64 = 5 * 60_000;
/// A terminal at least this wide shows the thread panel beside the channel; narrower ones
/// give the thread the whole chat area.
pub const THREAD_SPLIT_MIN_W: u16 = 90;
/// Dev mode: refresh the current network's dev info at least this often (epochs move
/// without any event the UI folds).
const DEV_REFRESH_MS: u64 = 5_000;

#[derive(Clone, Debug)]
pub struct Entry {
    pub line: ChatLine,
    /// Local error (red).
    pub error: bool,
    /// Raw text (banner, guide): rendered verbatim, no time/nick columns.
    pub raw: bool,
    /// Made by this UI (info, errors, banner), not part of the backend's history.
    pub local: bool,
}

impl Entry {
    pub fn backend(line: ChatLine) -> Entry {
        Entry { line, error: false, raw: false, local: false }
    }
}

/// Which pane the input line types into while a thread is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Chat,
    Thread,
}

/// Is this error "the server can't be reached right now" (queue and retry), as opposed
/// to "the server said no" (show it)?
pub fn is_offline_err(e: &ClientError) -> bool {
    use rainshadow_core::transport::TransportError;
    match e {
        ClientError::Offline(_) | ClientError::Transport(TransportError::Network(_)) => true,
        ClientError::Transport(TransportError::Server { status, .. }) => matches!(status, 502..=504),
        _ => false,
    }
}

/// `chat.example.net:7878` from `http://chat.example.net:7878/`.
pub fn host_of(url: &str) -> String {
    let s = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    s.trim_end_matches('/').to_string()
}

#[derive(Debug)]
pub struct BufView {
    pub info: BufferInfo,
    pub lines: Vec<Entry>,
    pub unread: usize,
    /// Unread lines that mention me.
    pub mentions: usize,
    pub highlight: bool,
    /// Rendered rows scrolled up from the bottom.
    pub scroll: usize,
    /// Nothing older to page in (start of history reached).
    pub exhausted: bool,
    /// `── 3 new since 18:20 ──` above the first line that was unread when I came here.
    pub divider: Option<Divider>,
    /// When I last switched away (this session), for the divider's "since".
    pub left_ms: u64,
    /// The weather lines (joins, topic) are shown one by one instead of folded (Alt-W).
    pub weather_open: bool,
    /// Unseen lines that need me (the core's count, kept current by events).
    pub for_you: usize,
}

/// Where the new lines start in a buffer I just came back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divider {
    /// `seq` of the first new line.
    pub seq: u64,
    pub count: usize,
    /// When I last read it, if known.
    pub since_ms: Option<u64>,
}

#[derive(Debug)]
pub struct ThreadView {
    pub buffer: BufferId,
    pub root: MsgId,
    pub ids: HashSet<MsgId>,
    pub lines: Vec<ChatLine>,
    /// Rendered rows scrolled up from the bottom of the thread pane.
    pub scroll: usize,
}

#[derive(Debug)]
pub struct SearchView {
    pub query: String,
    /// `None` = all buffers.
    pub scope: Option<BufferId>,
    /// Newest first.
    pub results: Vec<ChatLine>,
}

/// What a rendered chat row shows, for mouse hits.
#[derive(Clone, Debug, Default)]
pub struct RowHit {
    pub id: Option<MsgId>,
    pub nick: Option<String>,
    pub buffer: Option<BufferId>,
    /// Clicking this row opens the thread rooted here (it has replies).
    pub thread_root: Option<MsgId>,
    /// Columns (from the pane's left edge, end exclusive) of a file's name and save hint:
    /// a click there saves the file.
    pub file_cols: Option<(u16, u16)>,
}

/// One message pane of the last frame (channel or thread).
#[derive(Clone, Debug, Default)]
pub struct PaneHit {
    pub area: Rect,
    /// One per visible row, top to bottom.
    pub rows: Vec<RowHit>,
    /// First x of the msgid column, when it's shown.
    pub id_col_x: Option<u16>,
    /// x range of the nick column.
    pub nick_cols: (u16, u16),
}

/// Geometry of the last frame (filled by `ui::draw`), so clicks can be mapped back.
#[derive(Clone, Debug, Default)]
pub struct HitMap {
    pub buflist: Rect,
    /// The buffer each visible buffer-list row stands for (`None`: a divider).
    pub buflist_rows: Vec<Option<usize>>,
    pub chat: Rect,
    pub nicklist: Option<Rect>,
    /// One per visible chat row, top to bottom.
    pub chat_rows: Vec<RowHit>,
    /// First x of the msgid column, when it's shown.
    pub id_col_x: Option<u16>,
    /// First x of the `[reply]` column, when it's shown.
    pub reply_col_x: Option<u16>,
    /// x range of the nick column.
    pub nick_cols: (u16, u16),
    /// The chat view is scrolled to the top of what's loaded.
    pub at_top: bool,
    /// The thread pane, when a thread is open.
    pub thread: Option<PaneHit>,
    /// The palette's list rows and the index of the first item shown.
    pub palette: Option<(Rect, usize)>,
    /// The thread pane sits beside the channel (wide terminal) rather than replacing it.
    pub split: bool,
    /// `(y, x0, x1)` of the clickable `[N users]` indicator in the status bar.
    pub users_btn: Option<(u16, u16, u16)>,
}

pub struct App {
    backend: Arc<dyn Backend>,
    pub bufs: Vec<BufView>,
    pub cur: usize,
    pub input: String,
    /// Cursor position in chars.
    pub cursor: usize,
    history: Vec<String>,
    hist_pos: Option<usize>,
    hist_stash: String,
    pub show_ids: bool,
    pub thread: Option<ThreadView>,
    pub search: Option<SearchView>,
    /// The catch-up view, while open (it takes the chat area, like search).
    pub catchup: Option<CatchupView>,
    pub nicklist: Vec<Member>,
    pub nets: Vec<NetworkInfo>,
    pub tz_offset_secs: i32,
    /// "Today" for the time column, pinned (tests); `None`: the clock's.
    pub today_ms: Option<u64>,
    pub quit: bool,
    /// Last rendered chat height (for paging).
    pub chat_height: usize,
    pub cfg: TuiConfig,
    store: Store,
    /// Servers the poller can't reach right now.
    pub offline: BTreeSet<String>,
    /// Title-bar flash after a mention: (since ms, text).
    pub flash: Option<(u64, String)>,
    /// Ring the terminal bell after the next draw.
    bell: bool,
    /// `/set mouse` changed: the loop turns mouse capture on/off.
    pub mouse_changed: Option<bool>,
    pub hit: HitMap,
    default_nick: String,
    pending_switch: Option<BufferId>,
    nick_dirty: bool,
    nets_dirty: bool,
    /// History arrived from another of my devices: re-read everything.
    reload_dirty: bool,
    need_history: Vec<BufferId>,
    need_older: Option<BufferId>,
    /// The current buffer was viewed (switched to, or got lines while shown): tell the backend.
    read_dirty: bool,
    /// `/unread` was used here: don't mark it read again until the user switches away.
    unread_hold: Option<BufferId>,
    /// Remember the current buffer on disk.
    state_dirty: bool,
    /// `/network join` is pending: switch to the network once it completes.
    awaiting_join: bool,
    leave_armed: Option<(NetworkId, u64)>,
    /// The member panel is open (F3, `/names`, or the `[N users]` indicator).
    pub show_nicks: bool,
    /// Which pane the input types into while a thread is open.
    pub focus: Focus,
    /// Selected message (Alt-↑/↓): Enter on an empty input opens its thread.
    pub sel: Option<MsgId>,
    /// Threads in the current buffer, by root (repliers, new replies, following).
    pub threads: HashMap<MsgId, ThreadSummary>,
    /// Threads I follow, everywhere (their new replies are for me).
    pub followed: Vec<ThreadSummary>,
    /// My highlight words per network (they light up like my nick).
    pub highlights: HashMap<NetworkId, Vec<String>>,
    /// What catch-up shows, as last fetched.
    cu: CatchUp,
    threads_dirty: bool,
    /// A reply landed while a thread is open: tell the core I've seen it.
    thread_read_dirty: bool,
    followed_dirty: bool,
    highlights_dirty: bool,
    cu_dirty: bool,
    /// Buffers I came from, newest last (Alt-< and `/back` walk it).
    back: Vec<BufferId>,
    /// Since when each offline server has been out of reach (the banner waits a while).
    pub offline_since: HashMap<String, u64>,
    /// Outbox messages queued per server (from `Connectivity` events).
    pub queued: BTreeMap<String, usize>,
    /// "Back online" banner: (since ms, text).
    pub online_flash: Option<(u64, String)>,
    /// File transfers run as tasks (an upload can take a while) and report here: `Ok` text
    /// (if any) is shown as info, `Err` as an error. The main loop reads [`App::jobs_rx`].
    jobs_tx: tokio::sync::mpsc::UnboundedSender<Result<String, String>>,
    pub jobs_rx: Option<tokio::sync::mpsc::UnboundedReceiver<Result<String, String>>>,
    /// Open this thread on the next `sync` (clicks and keys can't await).
    need_thread: Option<(BufferId, MsgId, bool)>,
    /// The command palette, while open (Ctrl-K).
    pub palette: Option<Palette>,
    /// Load every network's members for the palette on the next `sync`.
    need_people: bool,
    /// A line chosen with the mouse, for the loop to submit.
    queued_line: Option<String>,
    /// Dev mode: the last `dev_info` per network and when it was fetched (for the title bar).
    pub dev: HashMap<NetworkId, (u64, DevNetworkInfo)>,
    /// Refetch the current network's dev info on the next `sync`.
    dev_dirty: bool,
    /// Files saved this session, by line: the line says `saved ✓`, `o` opens this copy
    /// instead of saving another, and the path in `saved …` is a link. Save tasks fill it.
    pub saved: Arc<Mutex<HashMap<MsgId, PathBuf>>>,
    /// Opens a saved file with the OS's default app (tests swap it out).
    pub opener: Opener,
    /// Where files are saved when no path is given (`None`: `~/Downloads`, else here).
    pub save_dir: Option<PathBuf>,
    /// Bots' activity lines (SPEC §8.13), oldest first; the core sends a clear for each.
    pub activity: Vec<rainshadow_core::BotActivity>,
}

/// Opens a file with the OS's default app; must not block.
pub type Opener = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

/// What a key did in select mode.
enum SelKey {
    /// Handled; maybe with a line to submit.
    Done(Option<String>),
    /// Not a select-mode key: handle it normally.
    Pass,
}

/// The catch-up view (Alt-0, `/catchup`): what's new everywhere, grouped by network. Built
/// from the buffers' state each frame, so it stays current while open.
#[derive(Debug, Default)]
pub struct CatchupView {
    /// Show only what's for me.
    pub for_you_only: bool,
}

/// One thing that needs me (the hotlist's "for you" part, Alt-A).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForYou {
    pub idx: usize,
    pub count: usize,
    pub what: ForYouKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForYouKind {
    /// Unread lines in a DM.
    Direct,
    /// Lines that mention me (or a highlight word).
    Mention,
    /// New replies in a thread; `about` is a couple of words from its root.
    Thread { root: MsgId, about: String },
}

/// Why a line is for me, in a few words (catch-up).
pub fn reason_text(r: &ForYouReason) -> String {
    match r {
        ForYouReason::Direct => "direct".into(),
        ForYouReason::Mention => "mentions you".into(),
        ForYouReason::Highlight(w) => format!("says “{}”", one_line(w)),
        ForYouReason::ReplyToMe => "replied to you".into(),
        ForYouReason::FollowedThread { .. } => "a thread you follow".into(),
    }
}

/// Two telling words from a thread's root, to name it in the hotlist: `stale join`.
pub fn thread_about(text: &str) -> String {
    const SKIP: &[&str] = &[
        "anyone", "seen", "with", "that", "this", "what", "when", "where", "about", "after", "before", "have",
        "does", "from", "there", "their", "your", "just", "some", "into", "should", "would", "could",
    ];
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .filter(|w| w.chars().count() > 3 && !SKIP.contains(&w.to_lowercase().as_str()))
        .take(2)
        .collect();
    if words.is_empty() {
        crate::format::truncate(text.trim(), 12)
    } else {
        words.join(" ").to_lowercase()
    }
}

/// `/notify` levels in words.
fn notify_words(l: NotifyLevel) -> &'static str {
    match l {
        NotifyLevel::All => "on every new line",
        NotifyLevel::ForYou => "only for what's for you (mentions, replies to you, followed threads)",
        NotifyLevel::Quiet => "never (quiet: it shows in catch-up as a count only)",
    }
}

/// Nicks who spoke in `lines`, most recent first.
pub fn recent_speakers(lines: &[Entry]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in lines.iter().rev() {
        if e.line.from.is_some() && !e.line.mine && !out.contains(&e.line.nick) {
            out.push(e.line.nick.clone());
        }
    }
    out
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A channel's sidebar section (my layout, else its shared group), lowercased: "" is the
/// unnamed one at the top.
pub fn section_key(info: &BufferInfo) -> String {
    info.section.as_deref().map(str::to_lowercase).unwrap_or_default()
}

fn local_line(buffer: BufferId, marker: &str, text: &str) -> ChatLine {
    ChatLine {
        id: None,
        buffer,
        from: None,
        nick: marker.into(),
        ts_ms: now_ms(),
        kind: LineKind::Notice,
        text: text.into(),
        reply_to: None,
        reply_count: 0,
        edited: false,
        reactions: vec![],
        mine: false,
        mentions_me: false,
        seq: 0,
        state: Default::default(),
        file: None,
        change: None,
        for_you: None,
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `~` and `~/…` → under `$HOME`.
fn expand_home(p: &str) -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    match (p, home) {
        ("~", Some(h)) => h,
        (p, Some(h)) if p.starts_with("~/") => h.join(&p[2..]),
        (p, _) => std::path::PathBuf::from(p),
    }
}

/// Where `/save` puts files by default: `~/Downloads` if it exists, else the current dir.
fn downloads_dir() -> std::path::PathBuf {
    let d = expand_home("~/Downloads");
    if d.is_dir() { d } else { std::path::PathBuf::from(".") }
}

/// A path as shown to the user: under the home directory as `~/…`.
pub fn tilde(p: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| !h.as_os_str().is_empty());
    match home.as_deref().and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    }
}

/// `file://` URL of an absolute path (percent-encoded), for OSC 8 links.
pub fn file_url(p: &Path) -> String {
    let mut out = String::from("file://");
    for b in p.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Kinds of file `o` / `/open` hands to the OS: documents, pictures, audio and video only
/// (`rainshadow_core::files::OPENABLE_EXTS`, shared with the desktop app). A file from
/// someone else must never run because a key was pressed.
pub fn openable(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(rainshadow_core::files::openable_name)
}

/// Open `path` with the OS's default app (`open` on macOS, `xdg-open` elsewhere): spawned
/// directly with the path as its one argument (no shell), reaped on a thread. Never under
/// `cargo test`.
fn os_open(path: &Path) -> std::io::Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    use std::process::{Command, Stdio};
    let prog = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    // Absolute, so it can't be taken for an option.
    let path = std::path::absolute(path)?;
    let mut child = Command::new(prog).arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Stable on-disk name of a buffer (for "reopen where I left off").
pub fn buf_key(id: &BufferId) -> String {
    match id {
        BufferId::Status => "status".into(),
        BufferId::Network(n) => format!("net:{}", hex(&n.0)),
        BufferId::Channel { network, id: group } => format!("channel:{}:{}", hex(&network.0), group.to_hex()),
        BufferId::Query { network, peer } => format!("query:{}:{}", hex(&network.0), peer.to_hex()),
    }
}

/// `3m`, `2h`, `4d` since `ms`.
pub fn ago(ms: u64, now: u64) -> String {
    if ms == 0 {
        return "?".into();
    }
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// Best effort: put `text` on the clipboard. Never under `cargo test`.
///
/// Sends OSC 52 so the terminal you're typing in sets *its* clipboard; that works over
/// SSH and through tmux (`set-clipboard on`), where a clipboard tool would only fill the
/// remote machine's clipboard. Also runs the system's clipboard tool
/// ([`clipboard_tools`]) for the local case and for terminals without OSC 52.
fn copy_to_clipboard(text: &str) -> bool {
    if cfg!(test) {
        return false;
    }
    let osc52 = crossterm::execute!(
        std::io::stdout(),
        crossterm::clipboard::CopyToClipboard::to_clipboard_from(text)
    )
    .is_ok();
    osc52 | clipboard_tool_write(text)
}

/// Which way a clipboard tool moves text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Clip {
    Copy,
    Paste,
}

/// A clipboard command: the program and its arguments. Text goes on stdin (copy) or comes
/// out on stdout (paste).
type ClipTool = (&'static str, &'static [&'static str]);

/// The system clipboard tools to try, in order; the first one that runs and exits 0 wins.
/// macOS has `pbcopy`/`pbpaste`. Elsewhere it's the Wayland tools (`wl-copy`/`wl-paste`)
/// when `WAYLAND_DISPLAY` is set, then the X11 ones, `xclip` and `xsel`; whatever is
/// installed. Nothing is required: without a tool, copy still sends OSC 52 and paste
/// falls back to the link being pasted into the command.
fn clipboard_tools(dir: Clip) -> Vec<ClipTool> {
    if cfg!(target_os = "macos") {
        return vec![match dir {
            Clip::Copy => ("pbcopy", &[]),
            Clip::Paste => ("pbpaste", &[]),
        }];
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty());
    unix_clipboard_tools(dir, wayland)
}

/// The Linux/BSD candidates for [`clipboard_tools`]: `wl-copy`/`wl-paste` first under
/// Wayland (X11 tools may still work there through XWayland, so they stay as fallbacks).
fn unix_clipboard_tools(dir: Clip, wayland: bool) -> Vec<ClipTool> {
    let mut tools: Vec<ClipTool> = Vec::new();
    if wayland {
        tools.push(match dir {
            Clip::Copy => ("wl-copy", &[]),
            Clip::Paste => ("wl-paste", &["--no-newline"]),
        });
    }
    tools.push(match dir {
        Clip::Copy => ("xclip", &["-selection", "clipboard"]),
        Clip::Paste => ("xclip", &["-selection", "clipboard", "-o"]),
    });
    tools.push(match dir {
        Clip::Copy => ("xsel", &["--clipboard", "--input"]),
        Clip::Paste => ("xsel", &["--clipboard", "--output"]),
    });
    tools
}

/// Pipe `text` into the first working clipboard tool. Output is discarded: a tool's
/// error message must not land on the TUI's screen.
fn clipboard_tool_write(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    for (prog, args) in clipboard_tools(Clip::Copy) {
        let Ok(mut child) = Command::new(prog)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let wrote = child
            .stdin
            .take()
            .is_some_and(|mut s| s.write_all(text.as_bytes()).is_ok());
        if child.wait().is_ok_and(|st| st.success()) && wrote {
            return true;
        }
    }
    false
}

/// Best effort: read the system clipboard with the first working tool
/// ([`clipboard_tools`]). Never under `cargo test`.
fn read_clipboard() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    use std::process::{Command, Stdio};
    for (prog, args) in clipboard_tools(Clip::Paste) {
        let Ok(out) = Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if out.status.success() {
            return Some(String::from_utf8_lossy(&out.stdout).into_owned());
        }
    }
    None
}

fn err_text(e: &ClientError) -> String {
    e.to_string()
}

/// A remote string on one line: sanitized, newlines folded (`push_local` splits on them).
fn one_line(s: &str) -> String {
    crate::format::clean(s).replace('\n', " ")
}

/// `inner → stored  cursor n` (dev mode).
fn dev_box(m: &DevMailbox) -> String {
    format!("{} → {}  cursor {}", m.inner, m.stored, m.cursor)
}

/// The first `n` characters (dev mode IDs are ASCII hex/base64url).
fn short(s: &str, n: usize) -> &str {
    s.get(..n).unwrap_or(s)
}

fn in_rect(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

impl App {
    /// Build the UI state from the backend's current local state. `store` decides where
    /// TUI settings live (`None` dir = in memory).
    pub async fn new(backend: Arc<dyn Backend>, tz_offset_secs: i32, store: Store) -> App {
        let default_nick = std::env::var("USER").unwrap_or_else(|_| "orca".into());
        let (cfg, warnings) = store.load();
        crate::theme::set_light(cfg.light);
        let (jobs_tx, jobs_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App {
            jobs_tx,
            jobs_rx: Some(jobs_rx),
            backend,
            bufs: vec![],
            cur: 0,
            input: String::new(),
            cursor: 0,
            history: vec![],
            hist_pos: None,
            hist_stash: String::new(),
            show_ids: cfg.ids,
            thread: None,
            search: None,
            catchup: None,
            nicklist: vec![],
            nets: vec![],
            tz_offset_secs,
            today_ms: None,
            quit: false,
            chat_height: 20,
            cfg,
            store,
            offline: BTreeSet::new(),
            flash: None,
            bell: false,
            mouse_changed: None,
            hit: HitMap::default(),
            default_nick,
            pending_switch: None,
            nick_dirty: true,
            nets_dirty: false,
            reload_dirty: false,
            need_history: vec![],
            need_older: None,
            read_dirty: true,
            unread_hold: None,
            state_dirty: false,
            awaiting_join: false,
            leave_armed: None,
            show_nicks: false,
            focus: Focus::Chat,
            sel: None,
            threads: HashMap::new(),
            followed: vec![],
            highlights: HashMap::new(),
            cu: CatchUp::default(),
            threads_dirty: true,
            thread_read_dirty: false,
            followed_dirty: true,
            highlights_dirty: true,
            cu_dirty: true,
            back: vec![],
            offline_since: HashMap::new(),
            queued: BTreeMap::new(),
            online_flash: None,
            need_thread: None,
            palette: None,
            need_people: false,
            queued_line: None,
            dev: HashMap::new(),
            dev_dirty: true,
            saved: Arc::default(),
            opener: Arc::new(os_open),
            save_dir: None,
            activity: Vec::new(),
        };
        app.reload().await;
        // Already offline at launch? Banner from the first frame, not the first event.
        for c in app.backend.connectivity().await {
            if c.queued > 0 {
                app.queued.insert(c.url.clone(), c.queued);
            }
            if !c.online {
                app.server_lost(&c.url);
            }
        }
        for w in warnings {
            app.push_local(Some(BufferId::Status), "!!", &w, true);
        }
        let has_server = !app.backend.servers().await.is_empty();
        app.show_guide(has_server, !app.nets.is_empty());
        // Reopen where we left off.
        if let Some(key) = app.backend.ui_state().await.and_then(|n| config::last_buffer(&n))
            && let Some(i) = app.bufs.iter().position(|b| buf_key(&b.info.id) == key).or_else(|| {
                // Saved before channels were keyed by group: `chan:<net>:#name`.
                let (net, name) = key.strip_prefix("chan:")?.split_once(':')?;
                app.bufs.iter().position(|b| {
                    matches!(&b.info.id, BufferId::Channel { network, .. } if hex(&network.0) == net)
                        && b.info.title == name
                })
            })
        {
            app.switch_to(i);
        }
        // Something is for me: start in catch-up (§0), unless turned off.
        if app.cfg.catchup {
            let cu = app.backend.catch_up(CATCHUP_LINES).await;
            if !cu.for_you.is_empty() {
                app.open_catchup();
                app.cu = cu;
                app.cu_dirty = false;
            }
        }
        app.state_dirty = false;
        app
    }

    /// First-run steps, in the status buffer, in the banner's colour.
    fn show_guide(&mut self, has_server: bool, has_network: bool) {
        let lines = help::guide(has_server, has_network);
        if lines.is_empty() {
            return;
        }
        let i = self.view_for(&BufferId::Status);
        self.bufs[i].lines.push(Self::raw_entry(""));
        for t in lines {
            self.bufs[i].lines.push(Self::raw_entry(&format!("   {t}")));
        }
    }

    fn raw_entry(t: &str) -> Entry {
        Entry { line: local_line(BufferId::Status, "", t), error: false, raw: true, local: true }
    }

    /// Re-read everything from the backend (startup, or after the event stream lagged).
    pub async fn reload(&mut self) {
        let cur_id = self.bufs.get(self.cur).map(|b| b.info.id.clone());
        self.nets = self.backend.networks().await;
        let infos = self.backend.buffers().await;
        let mut bufs = Vec::new();
        if !infos.iter().any(|b| b.id == BufferId::Status) {
            bufs.push(Self::empty_view(BufferInfo {
                id: BufferId::Status,
                title: "status".into(),
                topic: None,
                unread: 0,
                closed: false,
                invite_only: false,
                group: None,
                section: None,
                sort: 0,
                mentions: 0,
                last_activity_ms: 0,
                for_you: 0,
                notify: Default::default(),
                read: Default::default(),
            }));
        }
        for info in infos {
            let page = self.backend.history_before(&info.id, None, self.cfg.history).await.ok();
            let mut v = Self::empty_view(info);
            v.unread = v.info.unread;
            v.mentions = v.info.mentions;
            v.highlight = v.mentions > 0;
            v.for_you = v.info.for_you;
            if let Some(p) = page {
                v.exhausted = p.before.is_none();
                v.lines = p.lines.into_iter().map(Entry::backend).collect();
            }
            bufs.push(v);
        }
        // Keep the banner and local lines of the status buffer across reloads.
        if let Some(old) = self.bufs.iter_mut().find(|b| b.info.id == BufferId::Status) {
            if let Some(new) = bufs.iter_mut().find(|b| b.info.id == BufferId::Status) {
                let mut kept: Vec<Entry> = std::mem::take(&mut old.lines).into_iter().filter(|e| e.local).collect();
                kept.extend(std::mem::take(&mut new.lines));
                new.lines = kept;
            }
        } else if let Some(st) = bufs.iter_mut().find(|b| b.info.id == BufferId::Status) {
            let mut lines: Vec<Entry> = banner::banner_lines().into_iter().map(|t| Self::raw_entry(&t)).collect();
            lines.append(&mut st.lines);
            st.lines = lines;
        }
        self.bufs = bufs;
        self.sort_bufs();
        self.cur = cur_id
            .and_then(|id| self.bufs.iter().position(|b| b.info.id == id))
            .unwrap_or(0);
        self.place_divider(self.cur);
        let b = &mut self.bufs[self.cur];
        b.unread = 0;
        b.mentions = 0;
        b.for_you = 0;
        b.highlight = false;
        self.nick_dirty = true;
        self.read_dirty = true;
    }

    fn empty_view(info: BufferInfo) -> BufView {
        BufView {
            info,
            lines: vec![],
            unread: 0,
            mentions: 0,
            highlight: false,
            scroll: 0,
            exhausted: false,
            divider: None,
            left_ms: 0,
            weather_open: false,
            for_you: 0,
        }
    }

    // ------------------------------------------------------------------ accessors

    pub fn current(&self) -> &BufView {
        &self.bufs[self.cur]
    }

    pub fn current_id(&self) -> BufferId {
        self.bufs[self.cur].info.id.clone()
    }

    pub fn net_info(&self, id: NetworkId) -> Option<&NetworkInfo> {
        self.nets.iter().find(|n| n.id == id)
    }

    /// The network commands apply to: the current buffer's, else the only/first one.
    pub fn cur_net(&self) -> Option<NetworkId> {
        self.current().info.id.network().or_else(|| self.nets.first().map(|n| n.id))
    }

    pub fn my_nick(&self, net: Option<NetworkId>) -> Option<&str> {
        net.and_then(|n| self.net_info(n)).map(|n| n.my_nick.as_str())
    }

    /// Title of a buffer we know (search results show it).
    pub fn title_of(&self, id: &BufferId) -> String {
        self.idx_of(id).map(|i| self.bufs[i].info.title.clone()).unwrap_or_else(|| match id {
            BufferId::Channel { .. } => "#?".into(),
            _ => "?".into(),
        })
    }

    /// The flash text, if the title bar should flash now.
    /// Dev mode's title-bar marker for a buffer: `gid:<8 hex> e:<epoch>`, plus `g:<generation>`
    /// for a network buffer. From the cached dev info; `None` while dev mode is off.
    pub fn dev_marker(&self, id: &BufferId) -> Option<String> {
        if !self.cfg.dev {
            return None;
        }
        let (_, d) = self.dev.get(&id.network()?)?;
        match id {
            BufferId::Network(_) => {
                Some(format!("gid:{} e:{} g:{}", short(&d.network_id, 8), d.epoch, d.generation))
            }
            _ => {
                let g = d.groups.iter().find(|g| &g.buffer == id)?;
                Some(format!("gid:{} e:{}", short(&g.group_id, 8), g.epoch))
            }
        }
    }

    pub fn flash_text(&self) -> Option<&str> {
        self.flash.as_ref().filter(|(t, _)| now_ms().saturating_sub(*t) < FLASH_MS).map(|(_, s)| s.as_str())
    }

    /// The full-width weather banner above the title bar: only once a server has been out
    /// of reach for a while (short outages show in the status bar and on queued lines).
    pub fn banner(&self) -> Option<String> {
        let now = now_ms();
        let long = self.offline_since.values().any(|t| now.saturating_sub(*t) >= BANNER_AFTER_MS);
        if !long {
            return None;
        }
        let hosts: Vec<String> = self.offline.iter().map(|u| host_of(u)).collect();
        let nets: Vec<String> = self
            .nets
            .iter()
            .filter(|n| self.offline.contains(&n.server_url))
            .map(|n| one_line(&n.name))
            .collect();
        let over = if nets.is_empty() { hosts.join(", ") } else { nets.join(", ") };
        Some(format!(
            " rain over {over} · {} out of reach · trying again{} · /retry tries now",
            hosts.join(", "),
            self.waiting_text().map(|w| format!(" · {w}")).unwrap_or_default()
        ))
    }

    /// `1 waiting` / `3 waiting` while messages sit in the outbox.
    pub fn waiting_text(&self) -> Option<String> {
        match self.queued_total() {
            0 => None,
            n => Some(format!("{n} waiting")),
        }
    }

    /// The short "back online" note for the status bar, while it lasts.
    pub fn online_note(&self) -> Option<&str> {
        self.online_flash
            .as_ref()
            .filter(|(t, _)| now_ms().saturating_sub(*t) < ONLINE_FLASH_MS)
            .map(|(_, s)| s.as_str())
    }

    /// Messages queued in the outbox: the core's per-server counts, or (before the first
    /// `Connectivity` event) my pending lines in loaded views.
    pub fn queued_total(&self) -> usize {
        let n: usize = self.queued.values().sum();
        if n > 0 { n } else { self.undelivered().0 }
    }

    /// Input goes to the open thread (it has focus, or it's the only pane shown).
    pub fn thread_focused(&self) -> bool {
        self.thread.is_some() && (self.focus == Focus::Thread || !self.hit.split)
    }

    /// Server URL a buffer's messages go to.
    fn server_of(&self, b: &BufferId) -> Option<String> {
        b.network().and_then(|n| self.net_info(n)).map(|n| n.server_url.clone())
    }

    /// Root of the thread `id` belongs to, walking `reply_to` through what's loaded in
    /// buffer `i`. `None` if the chain leaves what's loaded.
    pub fn thread_root_in(&self, i: usize, id: MsgId) -> Option<MsgId> {
        let lines = &self.bufs.get(i)?.lines;
        let mut cur = id;
        for _ in 0..64 {
            let e = lines.iter().find(|e| e.line.id == Some(cur))?;
            match e.line.reply_to {
                Some(p) => cur = p,
                None => return Some(cur),
            }
        }
        None
    }

    /// Ring the terminal bell? (Consumes the request.)
    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell)
    }

    fn net_pos(&self, n: NetworkId) -> usize {
        self.nets.iter().position(|x| x.id == n).unwrap_or(usize::MAX / 2)
    }

    fn sort_bufs(&mut self) {
        let cur_id = self.bufs.get(self.cur).map(|b| b.info.id.clone());
        // Within a network: channels in my layout's order (the core's `sort`: sections
        // come out together, in my order), then DMs.
        let key = |app: &App, b: &BufView| -> (u8, usize, u8, u32, String) {
            match &b.info.id {
                BufferId::Status => (0, 0, 0, 0, String::new()),
                BufferId::Network(n) => (1, app.net_pos(*n), 0, 0, String::new()),
                BufferId::Channel { network, .. } => (1, app.net_pos(*network), 1, b.info.sort, b.info.title.clone()),
                BufferId::Query { network, .. } => {
                    (1, app.net_pos(*network), 2, 0, b.info.title.to_lowercase())
                }
            }
        };
        let mut bufs = std::mem::take(&mut self.bufs);
        bufs.sort_by_cached_key(|b| key(self, b));
        self.bufs = bufs;
        if let Some(id) = cur_id
            && let Some(i) = self.bufs.iter().position(|b| b.info.id == id)
        {
            self.cur = i;
        }
    }

    /// A channel was renamed. A channel is its group, so the core keeps the buffer
    /// (`from == to.id`) and only the title changes; a view moved to another id (lines,
    /// scroll, unread, thread, search) would carry on the same way.
    fn rename_view(&mut self, from: &BufferId, to: BufferInfo) {
        let id = to.id.clone();
        let fix = |b: &mut BufferId| {
            if b == from {
                *b = id.clone();
            }
        };
        match self.idx_of(from) {
            Some(i) => {
                let v = &mut self.bufs[i];
                for e in v.lines.iter_mut() {
                    fix(&mut e.line.buffer);
                }
                v.info = BufferInfo { unread: v.info.unread, mentions: v.info.mentions, ..to };
            }
            None => {
                self.bufs.push(Self::empty_view(to));
                self.need_history.push(id.clone());
            }
        }
        if let Some(t) = self.thread.as_mut() {
            fix(&mut t.buffer);
            t.lines.iter_mut().for_each(|l| fix(&mut l.buffer));
        }
        if let Some(s) = self.search.as_mut() {
            if let Some(b) = s.scope.as_mut() {
                fix(b);
            }
            s.results.iter_mut().for_each(|l| fix(&mut l.buffer));
        }
        for b in self.need_history.iter_mut().chain(self.unread_hold.iter_mut()).chain(self.pending_switch.iter_mut()) {
            fix(b);
        }
        self.sort_bufs();
        self.nick_dirty = true;
        self.state_dirty = true;
    }

    fn idx_of(&self, id: &BufferId) -> Option<usize> {
        self.bufs.iter().position(|b| &b.info.id == id)
    }

    /// Find or create a view for `id` (placeholder title until the backend tells us more).
    fn view_for(&mut self, id: &BufferId) -> usize {
        if let Some(i) = self.idx_of(id) {
            return i;
        }
        let title = match id {
            BufferId::Status => "status".to_string(),
            BufferId::Network(n) => self.net_info(*n).map(|n| n.name.clone()).unwrap_or_else(|| n.to_string()),
            // Until the core's BufferOpened/BufferUpdated brings the display name.
            BufferId::Channel { .. } => "#?".to_string(),
            BufferId::Query { peer, .. } => peer.to_hex()[..8].to_string(),
        };
        let v = Self::empty_view(BufferInfo {
            id: id.clone(),
            title,
            topic: None,
            unread: 0,
            closed: false,
            invite_only: false,
            group: None,
            section: None,
            sort: 0,
            mentions: 0,
            last_activity_ms: 0,
            for_you: 0,
            notify: Default::default(),
            read: Default::default(),
        });
        self.bufs.push(v);
        self.sort_bufs();
        if *id != BufferId::Status {
            self.need_history.push(id.clone());
        }
        self.idx_of(id).expect("just added")
    }

    pub fn switch_to(&mut self, idx: usize) {
        if idx < self.bufs.len() {
            if self.cur != idx {
                self.unread_hold = None;
                if let Some(old) = self.bufs.get_mut(self.cur) {
                    old.left_ms = now_ms();
                    old.divider = None;
                    let id = old.info.id.clone();
                    self.back.retain(|b| *b != id);
                    self.back.push(id);
                    if self.back.len() > 50 {
                        self.back.remove(0);
                    }
                }
            }
            self.cur = idx;
            self.place_divider(idx);
            let b = &mut self.bufs[idx];
            b.unread = 0;
            b.mentions = 0;
            b.for_you = 0;
            b.highlight = false;
            b.scroll = 0;
            self.thread = None;
            self.search = None;
            self.catchup = None;
            self.focus = Focus::Chat;
            self.sel = None;
            self.nick_dirty = true;
            self.threads_dirty = true;
            self.read_dirty = true;
            self.state_dirty = true;
        }
    }

    /// Alt-0 / `/catchup`: what's new everywhere, in the chat area.
    pub fn open_catchup(&mut self) {
        self.catchup = Some(CatchupView::default());
        self.cu_dirty = true;
        self.thread = None;
        self.search = None;
        self.sel = None;
        self.focus = Focus::Chat;
    }

    /// `/done [network]`: mark everything read (on that network), followed threads too,
    /// here on this machine. Returns how many buffers had something.
    async fn done(&mut self, net: Option<NetworkId>) -> usize {
        let mut n = 0;
        for b in self.bufs.iter_mut().filter(|b| net.is_none() || b.info.id.network() == net) {
            if b.unread > 0 || b.for_you > 0 || b.highlight {
                n += 1;
            }
            b.unread = 0;
            b.mentions = 0;
            b.for_you = 0;
            b.highlight = false;
        }
        self.backend.mark_all_read(net).await;
        self.threads_dirty = true;
        self.followed_dirty = true;
        self.cu_dirty = true;
        n
    }

    /// Mark where the unread lines of buffer `i` start, before its counters are cleared:
    /// at the core's persisted read position when it has one, else counted back.
    fn place_divider(&mut self, i: usize) {
        let b = &mut self.bufs[i];
        if b.unread == 0 || b.divider.is_some() {
            return;
        }
        let read = b.info.read;
        let countable = |e: &&Entry| !e.local && !e.line.mine && e.line.kind != LineKind::Notice;
        let at_read = (read.seq > 0)
            .then(|| b.lines.iter().filter(countable).find(|e| e.line.seq >= read.seq))
            .flatten();
        let first = at_read
            .or_else(|| b.lines.iter().rev().filter(countable).nth(b.unread - 1))
            .or_else(|| b.lines.iter().find(|e| !e.local))
            .map(|e| e.line.seq);
        if let Some(seq) = first {
            let since = if read.at_ms > 0 { read.at_ms } else { b.left_ms };
            b.divider = Some(Divider { seq, count: b.unread, since_ms: (since > 0).then_some(since) });
        }
    }

    /// What needs me, in buffer order: DMs, mentions (and highlights, replies to me), then
    /// new replies in threads I follow.
    pub fn for_you(&self) -> Vec<ForYou> {
        let mut v = Vec::new();
        for (i, b) in self.bufs.iter().enumerate() {
            if i == self.cur || b.info.notify == NotifyLevel::Quiet {
                continue;
            }
            // Followed threads are listed on their own; don't count their replies twice.
            let in_threads: usize = self.followed.iter().filter(|t| t.buffer == b.info.id).map(|t| t.new_replies).sum();
            let n = b.for_you.saturating_sub(in_threads);
            if n == 0 {
                continue;
            }
            let what = if matches!(b.info.id, BufferId::Query { .. }) { ForYouKind::Direct } else { ForYouKind::Mention };
            v.push(ForYou { idx: i, count: n, what });
        }
        for t in self.followed.iter().filter(|t| t.new_replies > 0) {
            let Some(i) = self.idx_of(&t.buffer) else { continue };
            let showing = self.thread.as_ref().is_some_and(|x| x.root == t.root);
            if showing {
                continue;
            }
            let text = self.bufs[i]
                .lines
                .iter()
                .find(|e| e.line.id == Some(t.root))
                .map(|e| crate::format::clean(&rainshadow_commands::markdown::plain(&e.line.text)))
                .unwrap_or_default();
            v.push(ForYou { idx: i, count: t.new_replies, what: ForYouKind::Thread { root: t.root, about: thread_about(&text) } });
        }
        v.sort_by_key(|f| (f.idx, matches!(f.what, ForYouKind::Thread { .. })));
        v
    }

    /// Words that light up in buffer lines on `net`: my nick there and my highlight words.
    pub fn me_words(&self, net: Option<NetworkId>) -> Vec<String> {
        let Some(net) = net else { return vec![] };
        let mut v: Vec<String> = self.my_nick(Some(net)).map(|n| vec![n.to_string()]).unwrap_or_default();
        v.extend(self.highlights.get(&net).cloned().unwrap_or_default());
        v
    }

    /// The sentence under a thread root (current buffer).
    pub fn thread_hint(&self, root: MsgId) -> crate::format::ThreadHint {
        match self.threads.get(&root) {
            Some(t) => crate::format::ThreadHint {
                repliers: t.repliers.clone(),
                new: if self.thread.as_ref().is_some_and(|x| x.root == root) { 0 } else { t.new_replies },
                following: t.following,
            },
            None => crate::format::ThreadHint::default(),
        }
    }

    /// `sealed → blackberry ruffles granny +you` (most recent speakers first), or `sealed → 23`
    /// once the names don't fit in `room` columns; `None` if even that doesn't fit, or where
    /// nothing I type is sent.
    pub fn audience(&self, room: usize) -> Option<String> {
        let b = self.current();
        match &b.info.id {
            BufferId::Status => None,
            BufferId::Network(n) => {
                let name = self.net_info(*n).map(|n| one_line(&n.name)).unwrap_or_default();
                Some(format!("{name}'s notices"))
            }
            _ if self.nicklist.is_empty() => None,
            _ => {
                let recent = recent_speakers(&b.lines);
                let mut others: Vec<String> = self.nicklist.iter().filter(|m| !m.is_me).map(|m| one_line(&m.nick)).collect();
                others.sort_by_key(|n| (recent.iter().position(|r| r == n).unwrap_or(usize::MAX), n.to_lowercase()));
                let names = if others.is_empty() { String::new() } else { format!("{} ", others.join(" ")) };
                let named = format!("sealed → {names}+you");
                let counted = format!("sealed → {}", self.nicklist.len());
                [named, counted].into_iter().find(|s| unicode_width::UnicodeWidthStr::width(s.as_str()) <= room)
            }
        }
    }

    /// The one-line receipt while the input is a `/command`: its signature, and what it
    /// does, who sees it and what the server sees when the catalog says.
    /// What the bots here say they are doing, for the hint row: "orcabot is thinking…" or
    /// "orcabot: searching email…". In the open thread's pane only that thread's; in the
    /// channel, the rest (thread ones say so).
    pub fn activity_line(&self) -> Option<String> {
        let here = self.current_id();
        let open = self.thread.as_ref().filter(|t| t.buffer == here && self.thread_focused()).map(|t| t.root);
        let parts: Vec<String> = self
            .activity
            .iter()
            .filter(|a| a.buffer == here && (open.is_none() || a.thread == open))
            .map(|a| {
                let nick = one_line(&a.nick);
                let what = match a.text.as_deref() {
                    Some("") | None => format!("{nick} is thinking…"),
                    Some(t) => format!("{nick}: {}…", one_line(t).trim_end_matches(['…', '.'])),
                };
                if a.thread.is_some() && open.is_none() { format!("{what} (in a thread)") } else { what }
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    pub fn receipt(&self) -> Option<String> {
        let rest = self.input.strip_prefix('/')?;
        if rest.starts_with('/') {
            return None;
        }
        let mut words = rest.split_whitespace();
        let name = words.next().unwrap_or("").to_lowercase();
        if name.is_empty() {
            return Some("/command · Tab completes · /help lists them".into());
        }
        let name = if name == "network" { words.next().map(|w| format!("network {w}")).unwrap_or(name) } else { name };
        let args: Vec<&str> = words.collect();
        let sig = crate::help::receipt(&name);
        let Some(eff) = rainshadow_commands::effects::effect(&name) else { return sig };
        // Fill the catalog's sentence with what's typed so far.
        let chan = args.iter().find(|a| a.starts_with('#')).map(|c| c.to_string()).or_else(|| {
            matches!(self.current_id(), BufferId::Channel { .. }).then(|| one_line(&self.current().info.title))
        });
        let net = self.cur_net().and_then(|n| self.net_info(n)).map(|n| one_line(&n.name));
        let first = args.first().map(|a| a.to_string());
        let mut vars: Vec<(&str, String)> = vec![];
        if let Some(n) = first.clone().filter(|a| !a.starts_with('#')) {
            vars.push(("nick", n.clone()));
            vars.push(("word", n.clone()));
            vars.push(("emoji", args.get(1).map(|e| e.to_string()).unwrap_or(n)));
        }
        if let Some(c) = chan {
            vars.push(("chan", c));
        }
        if let Some(n) = net {
            vars.push(("network", n));
        }
        let vars: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let undo = match eff.undo {
            rainshadow_commands::effects::Undo::Local(_) => "only on this machine".to_string(),
            rainshadow_commands::effects::Undo::Reversible(how) => format!("undo: {}", rainshadow_commands::effects::fill(how, &vars)),
            rainshadow_commands::effects::Undo::Irreversible(_) => "can't be undone".to_string(),
        };
        let usage = sig.as_deref().and_then(|s| s.split(" · ").next()).unwrap_or("");
        // Undo first (it's short and it's what matters before Enter), then what happens,
        // first sentence; `/help <name>` has the rest.
        let preview = eff.preview(&vars);
        let first = preview.split_inclusive(". ").next().unwrap_or(&preview).trim_end();
        Some(format!("{usage} · {undo} · {first} · /help {name}"))
    }

    /// While catch-up is open: the buffer of the line it shows with this msgid prefix.
    fn catchup_buffer_of(&self, prefix: &str) -> Option<BufferId> {
        self.catchup.as_ref()?;
        let lines = self.cu.for_you.iter().map(|f| &f.line).chain(self.cu.buffers.iter().flat_map(|b| b.lines.iter()));
        let hits: Vec<&BufferId> = lines.filter(|l| l.id.is_some_and(|id| id.matches_prefix(prefix))).map(|l| &l.buffer).collect();
        hits.first().filter(|b| hits.iter().all(|x| x == *b)).map(|b| (*b).clone())
    }

    /// The catch-up data (Alt-0), as last fetched.
    pub fn catchup_data(&self) -> &CatchUp {
        &self.cu
    }

    /// Alt-A / `/next`: the next thing that needs me (after the current buffer, wrapping).
    pub fn next_for_you(&mut self) -> bool {
        let items = self.for_you();
        // A thread here (not open yet) comes before the buffers after this one.
        let after = |f: &&ForYou| f.idx > self.cur || (f.idx == self.cur && matches!(f.what, ForYouKind::Thread { .. }));
        let Some(it) = items.iter().find(after).or_else(|| items.first()).cloned() else {
            return false;
        };
        self.switch_to(it.idx);
        if let ForYouKind::Thread { root, .. } = it.what {
            self.request_thread(root);
        }
        true
    }

    /// Alt-< / `/back`: the buffer I was in before this one.
    pub fn go_back(&mut self) -> bool {
        while let Some(id) = self.back.pop() {
            if let Some(i) = self.idx_of(&id)
                && i != self.cur
            {
                self.switch_to(i);
                // switch_to pushed the one we left; going back shouldn't bounce between two.
                let left = self.back.pop();
                if let Some(l) = left {
                    self.back.insert(0, l);
                }
                return true;
            }
        }
        false
    }

    fn push_local(&mut self, buffer: Option<BufferId>, marker: &str, text: &str, error: bool) {
        let id = buffer.unwrap_or_else(|| self.current_id());
        let i = self.view_for(&id);
        for t in text.lines() {
            self.bufs[i].lines.push(Entry { line: local_line(id.clone(), marker, t), error, raw: false, local: true });
        }
        if i != self.cur && error {
            self.bufs[i].highlight = true;
        }
    }

    /// Informational line in the current buffer.
    /// Show a freshly made recovery key (SPEC §3.3): once, as a block, with what it is for.
    fn show_recovery_key(&mut self, key: &str, rotated: bool) {
        self.push_local(None, "==", if rotated { "your new recovery key" } else { "your recovery key" }, false);
        self.info("");
        self.info(&format!("        {key}"));
        self.info("");
        self.info("write it down and keep it somewhere safe. It is shown only now and stored nowhere.");
        self.info("it takes your identity back on a new device if every device is lost or one is stolen,");
        self.info("and (gating on) is asked for before one of your devices can remove another.");
        if rotated {
            self.info("the old key stops working on every network as the new bindings land.");
        } else {
            self.info("each network you're on is bound to it over the next minute (/recovery status).");
        }
        self.info("typos are caught on entry; O, I and L are read as 0 and 1.");
    }

    pub fn info(&mut self, text: &str) {
        self.push_local(None, "--", text, false);
    }

    pub fn error(&mut self, text: &str) {
        self.push_local(None, "!!", text, true);
    }

    /// A file transfer task finished (see `jobs_tx`).
    pub fn on_job(&mut self, r: Result<String, String>) {
        match r {
            Ok(t) if t.is_empty() => {}
            Ok(t) => self.info(&t),
            Err(e) => self.error(&e),
        }
    }

    // ------------------------------------------------------------------ events

    pub fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Line(l) => self.add_line(l),
            Event::LineUpdated(l) => {
                if let Some(i) = self.idx_of(&l.buffer)
                    && let Some(e) = self.bufs[i].lines.iter_mut().find(|e| e.line.id.is_some() && e.line.id == l.id)
                {
                    e.line = l.clone();
                }
                if let Some(t) = self.thread.as_mut()
                    && let Some(x) = t.lines.iter_mut().find(|x| x.id == l.id)
                {
                    *x = l;
                }
            }
            Event::BufferOpened(info) => {
                let id = info.id.clone();
                match self.idx_of(&id) {
                    Some(i) => self.bufs[i].info = info,
                    None => {
                        self.bufs.push(Self::empty_view(info));
                        self.need_history.push(id.clone());
                        self.sort_bufs();
                    }
                }
                if let BufferId::Network(_) = id {
                    self.nets_dirty = true;
                }
                self.dev_dirty = true;
                if self.pending_switch.as_ref() == Some(&id) {
                    self.pending_switch = None;
                    if let Some(i) = self.idx_of(&id) {
                        self.switch_to(i);
                    }
                }
            }
            Event::BufferClosed(id) => {
                self.activity.retain(|a| a.buffer != id);
                self.close_view(&id)
            }
            Event::Activity(a) => {
                let at = self.activity.iter().position(|x| x.buffer == a.buffer && x.member == a.member);
                match (at, a.text.is_some()) {
                    (Some(i), true) => self.activity[i] = a,
                    (None, true) => self.activity.push(a),
                    (Some(i), false) => {
                        self.activity.remove(i);
                    }
                    (None, false) => {}
                }
            }
            Event::BufferRenamed { from, to } => {
                self.dev_dirty = true;
                self.rename_view(&from, to)
            }
            Event::Topic { buffer, topic, .. } => {
                let i = self.view_for(&buffer);
                self.bufs[i].info.topic = Some(topic);
            }
            Event::MembersChanged(_) => {
                self.nick_dirty = true;
                self.nets_dirty = true;
                self.dev_dirty = true;
            }
            Event::NetworkJoined(info) => {
                self.highlights_dirty = true;
                let text = format!("joined network {} as {}", info.name, info.my_nick);
                self.nets_dirty = true;
                if !self.nets.iter().any(|n| n.id == info.id) {
                    self.nets.push(info.clone());
                }
                self.push_local(Some(BufferId::Network(info.id)), "--", &text, false);
                self.push_local(Some(BufferId::Status), "--", &text, false);
                if std::mem::take(&mut self.awaiting_join) {
                    self.go_to(BufferId::Network(info.id));
                }
            }
            Event::DirectoryChanged(_) => {}
            Event::Status { buffer, text } => self.push_local(Some(buffer), "--", &text, false),
            Event::Error { buffer, text } => {
                self.push_local(Some(buffer.unwrap_or(BufferId::Status)), "!!", &text, true)
            }
            Event::BufferUpdated(info) => {
                self.cu_dirty = true;
                let Some(i) = self.idx_of(&info.id) else { return };
                let held = self.unread_hold.as_ref() == Some(&info.id);
                let b = &mut self.bufs[i];
                b.info.title = info.title.clone();
                b.info.topic = info.topic.clone();
                b.info.closed = info.closed;
                b.info.invite_only = info.invite_only;
                let regrouped = b.info.section != info.section || b.info.sort != info.sort;
                b.info.group = info.group.clone();
                b.info.section = info.section.clone();
                b.info.sort = info.sort;
                b.info.last_activity_ms = info.last_activity_ms;
                b.info.notify = info.notify;
                b.info.read = info.read;
                b.info.for_you = info.for_you;
                if i != self.cur || held {
                    b.unread = info.unread;
                    b.mentions = info.mentions;
                    b.highlight = info.mentions > 0;
                    b.for_you = info.for_you;
                } else if info.unread > 0 {
                    // Counted while I'm looking at it: clear it in the backend too.
                    self.read_dirty = true;
                }
                if regrouped {
                    self.sort_bufs();
                }
            }
            Event::NetworkUpdated(info) => {
                self.dev_dirty = true;
                let moved = self.nets.iter().find(|n| n.id == info.id).is_none_or(|n| n.sort != info.sort);
                if let Some(n) = self.nets.iter_mut().find(|n| n.id == info.id) {
                    *n = info.clone();
                } else {
                    self.nets.push(info.clone());
                }
                if moved {
                    self.nets.sort_by_key(|n| n.sort);
                    self.sort_bufs();
                }
                if let Some(i) = self.idx_of(&BufferId::Network(info.id)) {
                    self.bufs[i].info.title = info.name.clone();
                }
                self.nick_dirty = true;
            }
            Event::NetworkLeft(id) => {
                // The core already closed the buffers and said why (a Status line); this
                // just cleans up anything left and shows the guide if nothing is left.
                let gone: Vec<BufferId> =
                    self.bufs.iter().filter(|b| b.info.id.network() == Some(id)).map(|b| b.info.id.clone()).collect();
                for b in gone {
                    self.close_view(&b);
                }
                self.nets.retain(|n| n.id != id);
                self.dev.remove(&id);
                if self.nets.is_empty() {
                    self.show_guide(true, false);
                }
            }
            Event::ServerStatus { url, reachable, .. } => {
                if reachable {
                    self.server_back(&url);
                } else {
                    self.server_lost(&url);
                }
            }
            Event::Connectivity { server_url, online, queued, .. } => {
                // Count first, so "back online · sending N" reports the right number.
                if queued > 0 || !online {
                    self.queued.insert(server_url.clone(), queued);
                }
                if online {
                    self.server_back(&server_url);
                    if queued == 0 {
                        self.queued.remove(&server_url);
                    }
                } else {
                    self.server_lost(&server_url);
                }
            }
            // Shown by /server list; nothing to keep here.
            Event::ServerUpdated(_) => {}
            // An in-progress seam ("removing scarlet…") settled: same line, final words.
            Event::SeamUpdated(l) => {
                if let Some(i) = self.idx_of(&l.buffer)
                    && let Some(e) = self.bufs[i].lines.iter_mut().find(|e| !e.local && e.line.seq == l.seq)
                {
                    e.line = l;
                }
            }
            Event::ThreadUpdated(t) => {
                self.followed.retain(|x| !(x.buffer == t.buffer && x.root == t.root));
                if t.following {
                    self.followed.push(t.clone());
                }
                if self.current_id() == t.buffer {
                    self.threads.insert(t.root, t);
                }
                self.cu_dirty = true;
            }
            // Notify keys only matter to a phone's notification extension.
            Event::PushKeysChanged => {}
            Event::HistoryChanged(_) => self.reload_dirty = true,
            // The network buffer gets a notice when it's sent or has failed.
            Event::HistoryTransfer(_) => {}
            // A device waits for its code (SPEC §3.2): the network buffer has the notice;
            // say it where I am too, loudly, since nothing else happens until I answer.
            Event::DeviceLinkRequest(r) => {
                let fp = crate::trust::fp_groups(&r.fingerprint.to_hex());
                let text = format!(
                    "a device asks to be added as you ({}, fingerprint {fp}): if it's yours, type /device confirm <the code it shows>",
                    one_line(&r.name)
                );
                self.push_local(None, "!!", &text, true);
            }
            // The core's status line has the code; nothing more to show.
            Event::DeviceLinkCode { .. } => {}
            // The network buffer has the suggestion; repeat it where I am.
            Event::RecoverySuggested => {
                self.push_local(
                    None,
                    "==",
                    "no recovery key yet: /recovery setup shows one to write down (it takes your identity back if your devices are lost or stolen); /recovery skip stops this",
                    false,
                );
            }
            // Someone came in on my invite: the one moment I'm sure to be looking, so the
            // comparison is right here, with the command that records it. (The core also
            // leaves both fingerprints as a notice in the network buffer.)
            Event::InviteAdmitted(a) => {
                let who = one_line(&a.nick);
                let shown = one_line(&a.shown_as);
                let note = a.note.as_deref().map(|n| format!(" (the invite for {})", one_line(n))).unwrap_or_default();
                let theirs = crate::trust::fp_groups(&a.fingerprint.to_hex());
                let mine = crate::trust::fp_groups(&a.my_fingerprint.to_hex());
                let mut lines = vec![
                    (
                        "==",
                        format!("{who} is in{note}: compare fingerprints out loud, then /verify {shown}"),
                        true,
                    ),
                    ("  ", format!("they read you theirs; it should be:  {theirs}"), false),
                    ("  ", format!("you read them yours:                 {mine}"), false),
                ];
                if shown != who {
                    lines.push((
                        "  ",
                        format!("they show as {shown} until their nick arrives; /whois {shown} shows this again"),
                        false,
                    ));
                } else {
                    lines.push(("  ", format!("/whois {shown} shows this again"), false));
                }
                let net_buf = BufferId::Network(a.network);
                let here = self.current_id();
                for (marker, text, alert) in lines {
                    self.push_local(Some(net_buf.clone()), marker, &text, alert);
                    if here != net_buf {
                        self.push_local(Some(here.clone()), marker, &text, alert);
                    }
                }
                self.nick_dirty = true;
            }
            // Someone whose key I compared has a different one now: say it loudly, where
            // I'll see it. (The core also leaves a notice in the network buffer.)
            Event::ComparedKeyChanged { network, nick, compared_ms, .. } => {
                let when = crate::format::fmt_time(compared_ms, self.tz_offset_secs, "%d %b");
                let text = format!(
                    "{}'s key is not the one you compared on {when}. It may not be them: compare again (/whois {0}, then /verify {0})",
                    one_line(&nick)
                );
                self.push_local(None, "!!", &text, true);
                if self.cur_net() != Some(network) {
                    self.push_local(Some(BufferId::Network(network)), "!!", &text, true);
                }
                self.nick_dirty = true;
            }
            // A discarded message is gone for good; parents' reply counts arrive as
            // LineUpdated.
            Event::LineRemoved { buffer, id } => {
                if let Some(i) = self.idx_of(&buffer) {
                    self.bufs[i].lines.retain(|e| e.line.id != Some(id));
                }
                if let Some(t) = self.thread.as_mut()
                    && t.buffer == buffer
                {
                    t.lines.retain(|l| l.id != Some(id));
                    t.ids.remove(&id);
                }
            }
        }
    }

    /// A server stopped answering: banner up, one quiet line in the status buffer.
    fn server_lost(&mut self, url: &str) {
        if self.offline.insert(url.to_string()) {
            self.online_flash = None;
            self.offline_since.insert(url.to_string(), now_ms());
            self.push_local(
                Some(BufferId::Status),
                "--",
                &format!("lost {}; messages you send are queued and go out when it's back", host_of(url)),
                false,
            );
        }
    }

    /// A server answers again: banner flips to "back online" briefly, the outbox flushes.
    fn server_back(&mut self, url: &str) {
        if self.offline.remove(url) {
            self.offline_since.remove(url);
            let n = self.queued.get(url).copied().unwrap_or(0);
            let sending = match n {
                0 => String::new(),
                n => format!(" · sending {n}"),
            };
            self.online_flash = Some((now_ms(), format!("back online{sending}")));
            self.push_local(Some(BufferId::Status), "--", &format!("{} is reachable again", host_of(url)), false);
        }
    }

    fn close_view(&mut self, id: &BufferId) {
        if let Some(i) = self.idx_of(id) {
            let cur_id = self.current_id();
            self.bufs.remove(i);
            if self.thread.as_ref().is_some_and(|t| &t.buffer == id) {
                self.thread = None;
            }
            self.cur = if &cur_id == id {
                i.saturating_sub(1).min(self.bufs.len().saturating_sub(1))
            } else {
                self.idx_of(&cur_id).unwrap_or(0)
            };
            self.nick_dirty = true;
            self.state_dirty = true;
        }
    }

    fn add_line(&mut self, l: ChatLine) {
        let i = self.view_for(&l.buffer);
        if l.id.is_some() && self.bufs[i].lines.iter().any(|e| e.line.id == l.id) {
            return;
        }
        if let Some(t) = self.thread.as_mut()
            && t.buffer == l.buffer
            && l.reply_to.is_some_and(|p| t.ids.contains(&p))
        {
            if let Some(id) = l.id {
                t.ids.insert(id);
            }
            t.lines.push(l.clone());
        }
        let counts = !l.mine && l.kind != LineKind::Notice;
        let quiet = self.bufs[i].info.notify == NotifyLevel::Quiet;
        // The core says when a line is for me (mentions, highlights, replies to me, followed
        // threads, DMs), and never in a quiet buffer.
        let mention = counts && !quiet && (l.for_you.is_some() || l.mentions_me);
        if mention {
            if self.cfg.bell.audible() {
                self.bell = true;
            }
            if self.cfg.bell.visual() {
                let title = self.bufs[i].info.title.clone();
                let text: String = rainshadow_commands::markdown::plain(&l.text).replace('\n', " ").chars().take(80).collect();
                self.flash = Some((now_ms(), format!("{} in {title}: {text}", l.nick)));
            }
        }
        let b = &mut self.bufs[i];
        if i != self.cur {
            if counts {
                b.unread += 1;
            }
            if mention {
                b.mentions += 1;
                b.for_you += 1;
                b.highlight = true;
            }
        } else {
            self.read_dirty = true;
            if b.scroll > 0 {
                b.scroll += 1;
            }
        }
        let reply = l.reply_to.is_some();
        b.lines.push(Entry::backend(l));
        // Thread sentences and catch-up follow from the core's summaries.
        self.cu_dirty = true;
        if reply {
            self.threads_dirty |= i == self.cur;
            self.followed_dirty = true;
            if self.thread.is_some() {
                self.thread_read_dirty = true;
            }
        }
    }

    /// Follow-up work requested by events and keys (backend reads). Call once per loop turn.
    pub async fn sync(&mut self) {
        if let Some((b, root, focus)) = self.need_thread.take() {
            match self.open_thread(b, root).await {
                Ok(()) if !focus => self.focus = Focus::Chat,
                Ok(()) => {}
                Err(e) => self.report(&e),
            }
        }
        if self.reload_dirty {
            self.reload_dirty = false;
            self.reload().await;
        }
        if self.nets_dirty {
            self.nets_dirty = false;
            self.nets = self.backend.networks().await;
            for b in self.bufs.iter_mut() {
                if let BufferId::Network(n) = b.info.id
                    && let Some(ni) = self.nets.iter().find(|x| x.id == n)
                {
                    b.info.title = ni.name.clone();
                }
            }
            self.sort_bufs();
        }
        for id in std::mem::take(&mut self.need_history) {
            if let Ok(page) = self.backend.history_before(&id, None, self.cfg.history).await
                && let Some(i) = self.idx_of(&id)
            {
                // Backend history is authoritative; keep only our local lines.
                let local: Vec<Entry> = self.bufs[i].lines.drain(..).filter(|e| e.local).collect();
                self.bufs[i].exhausted = page.before.is_none();
                self.bufs[i].lines = page.lines.into_iter().map(Entry::backend).collect();
                self.bufs[i].lines.extend(local);
            }
            // Titles for queries come from the backend.
            if matches!(id, BufferId::Query { .. }) {
                let infos = self.backend.buffers().await;
                if let (Some(info), Some(i)) = (infos.into_iter().find(|b| b.id == id), self.idx_of(&id)) {
                    self.bufs[i].info = info;
                }
            }
        }
        if let Some(id) = self.need_older.take() {
            self.load_older(&id).await;
        }
        if self.read_dirty && !self.bufs.is_empty() {
            self.read_dirty = false;
            let id = self.current_id();
            if self.unread_hold.as_ref() != Some(&id) {
                self.backend.mark_read(&id).await;
            }
        }
        if self.nick_dirty {
            self.nick_dirty = false;
            let id = self.current_id();
            self.nicklist = if id == BufferId::Status {
                vec![]
            } else {
                let mut v = self.backend.names(&id).await.unwrap_or_default();
                v.sort_by(|a, b| b.op.cmp(&a.op).then(a.nick.to_lowercase().cmp(&b.nick.to_lowercase())));
                v
            };
        }
        if std::mem::take(&mut self.threads_dirty) {
            let id = self.current_id();
            self.threads = match id {
                BufferId::Channel { .. } | BufferId::Query { .. } => self
                    .backend
                    .thread_summaries(&id)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|t| (t.root, t))
                    .collect(),
                _ => HashMap::new(),
            };
        }
        if std::mem::take(&mut self.thread_read_dirty)
            && let Some(t) = &self.thread
        {
            let (b, root) = (t.buffer.clone(), t.root);
            self.backend.mark_thread_read(&b, root).await.ok();
        }
        if std::mem::take(&mut self.followed_dirty) {
            self.followed = self.backend.followed_threads().await;
        }
        if std::mem::take(&mut self.highlights_dirty) {
            self.highlights.clear();
            for n in self.nets.clone() {
                let words = self.backend.highlights(n.id).await.unwrap_or_default();
                if !words.is_empty() {
                    self.highlights.insert(n.id, words);
                }
            }
        }
        if self.catchup.is_some() && std::mem::take(&mut self.cu_dirty) {
            self.cu = self.backend.catch_up(CATCHUP_LINES).await;
        }
        if self.cfg.dev
            && let Some(net) = self.cur_net()
        {
            let now = now_ms();
            let stale = self.dev.get(&net).is_none_or(|(at, _)| now.saturating_sub(*at) >= DEV_REFRESH_MS);
            if std::mem::take(&mut self.dev_dirty) || stale {
                match self.backend.dev_info(net).await {
                    Ok(d) => {
                        self.dev.insert(net, (now, d));
                    }
                    Err(_) => {
                        self.dev.remove(&net);
                    }
                }
            }
        }
        if std::mem::take(&mut self.need_people) && self.palette.is_some() {
            let mut people = Vec::new();
            let mut listed = Vec::new();
            for n in self.nets.clone() {
                for c in self.backend.list_channels(n.id).await.unwrap_or_default() {
                    if !c.closed {
                        let joined = c.buffer.is_some();
                        listed.push(palette::Listed { network: n.id, net_name: n.name.clone(), name: c.name, topic: c.topic, joined });
                    }
                }
                for m in self.backend.names(&BufferId::Network(n.id)).await.unwrap_or_default() {
                    if !m.is_me {
                        people.push(palette::Person { network: n.id, net_name: n.name.clone(), nick: m.nick });
                    }
                }
            }
            if let Some(p) = self.palette.as_mut() {
                p.people = people;
                p.listed = listed;
            }
        }
        // Buffers come and go (and unread counts change) while it's open.
        self.refresh_palette();
        if std::mem::take(&mut self.state_dirty) && !self.bufs.is_empty() {
            // Best effort: the note only names a buffer, and a failed save shows elsewhere.
            let _ = self.backend.set_ui_state(&config::last_buffer_note(&buf_key(&self.current_id()))).await;
        }
    }

    /// Open the thread rooted at `root` in the thread panel, with the input on it.
    async fn open_thread(&mut self, b: BufferId, root: MsgId) -> Result<(), ClientError> {
        let lines = self.backend.thread(&b, root).await?;
        let ids = lines.iter().filter_map(|l| l.id).collect();
        self.search = None;
        self.backend.mark_thread_read(&b, root).await.ok();
        self.threads_dirty = true;
        self.followed_dirty = true;
        self.thread = Some(ThreadView { buffer: b, root, ids, lines, scroll: 0 });
        self.focus = Focus::Thread;
        Ok(())
    }

    /// Show a command error: one friendly line when it's just "the server is unreachable".
    fn report(&mut self, e: &ClientError) {
        if is_offline_err(e) {
            let id = self.target_buffer();
            let url = self.server_of(&id).or_else(|| self.offline.iter().next().cloned());
            if let Some(u) = &url {
                self.server_lost(u);
            }
            let host = url.as_deref().map(host_of).unwrap_or_else(|| "the server".into());
            let text = match e {
                ClientError::Offline(msg) => msg.clone(),
                _ => format!("offline: can't reach {host} right now; try again once it's back (the banner goes away)"),
            };
            let dup = self.bufs[self.cur].lines.last().is_some_and(|e| e.error && e.line.text == text);
            if !dup {
                self.error(&text);
            }
        } else {
            self.error(&err_text(e));
        }
    }

    /// My queued (`Pending`) and failed lines in loaded views: `(pending, failed)`.
    pub fn undelivered(&self) -> (usize, usize) {
        let mut p = 0;
        let mut f = 0;
        for b in &self.bufs {
            for e in &b.lines {
                match e.line.state {
                    LineState::Pending => p += 1,
                    LineState::Failed(_) => f += 1,
                    LineState::Sent => {}
                }
            }
        }
        (p, f)
    }

    /// `/retry [msgid]`: probe offline servers now (the core flushes its outbox when they
    /// answer) and put failed messages back in the outbox, keeping their ids and places.
    async fn retry(&mut self, only: Option<MsgId>) -> Result<usize, ClientError> {
        let failed: Vec<MsgId> = match only {
            Some(id) => vec![id],
            None => self
                .bufs
                .iter()
                .flat_map(|b| b.lines.iter())
                .filter(|e| e.line.mine && matches!(e.line.state, LineState::Failed(_)))
                .filter_map(|e| e.line.id)
                .collect(),
        };
        for id in &failed {
            self.backend.retry_pending(*id).await?;
        }
        self.backend.retry_now().await;
        Ok(failed.len())
    }

    /// `/discard [all]`: drop failed messages for good; with `all`, also everything still
    /// queued. The core removes the lines (`Event::LineRemoved`).
    async fn discard(&mut self, all: bool) -> Result<usize, ClientError> {
        let mut ids: Vec<MsgId> = self
            .bufs
            .iter()
            .flat_map(|b| b.lines.iter())
            .filter(|e| e.line.mine && matches!(e.line.state, LineState::Failed(_)))
            .filter_map(|e| e.line.id)
            .collect();
        if all {
            ids.extend(self.backend.outbox().await.into_iter().map(|p| p.id));
        }
        for id in &ids {
            self.backend.discard_pending(*id).await?;
        }
        Ok(ids.len())
    }

    /// Page older history into `id` (PgUp / wheel at the top).
    async fn load_older(&mut self, id: &BufferId) {
        let Some(i) = self.idx_of(id) else { return };
        if self.bufs[i].exhausted || *id == BufferId::Status {
            return;
        }
        let Some(oldest) = self.bufs[i].lines.iter().find(|e| !e.local).map(|e| e.line.seq) else {
            self.bufs[i].exhausted = true;
            return;
        };
        if oldest == 0 {
            self.bufs[i].exhausted = true;
            return;
        }
        match self.backend.history_before(id, Some(oldest), self.cfg.history.min(500)).await {
            Ok(page) => {
                let Some(i) = self.idx_of(id) else { return };
                let step = self.chat_height.saturating_sub(2).max(1);
                let b = &mut self.bufs[i];
                b.exhausted = page.before.is_none() || page.lines.is_empty();
                let n = page.lines.len();
                let mut older: Vec<Entry> = page.lines.into_iter().map(Entry::backend).collect();
                older.append(&mut b.lines);
                b.lines = older;
                // Move into what was just loaded.
                if n > 0 {
                    b.scroll += step;
                }
            }
            Err(e) => self.error(&err_text(&e)),
        }
    }

    // ------------------------------------------------------------------ keys and mouse

    /// Bracketed paste: insert at the cursor as one piece. Newlines become spaces so a
    /// multi-line paste (e.g. a wrapped invite link) doesn't submit half a command.
    pub fn on_paste(&mut self, text: &str) {
        // Rejoin a link wrapped across lines first: flattening line breaks into spaces would
        // make the wrap look like the end of the link.
        let text = match text.find("rainshadow://") {
            Some(i) => {
                let (link, rest) = command::split_link(&text[i..]);
                let sep = if rest.is_empty() { "" } else { " " };
                format!("{}{link}{sep}{rest}", &text[..i])
            }
            None => text.to_string(),
        };
        let text: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        self.insert(&text);
    }

    fn insert(&mut self, text: &str) {
        let at = self.byte_at(self.cursor);
        self.input.insert_str(at, text);
        self.cursor += text.chars().count();
        self.hist_pos = None;
    }

    fn scroll_up(&mut self, rows: usize) {
        if self.search.is_some() || self.catchup.is_some() {
            return;
        }
        if self.thread_focused() {
            if let Some(t) = self.thread.as_mut() {
                t.scroll += rows;
            }
            return;
        }
        if self.hit.at_top {
            self.need_older = Some(self.current_id());
        }
        self.bufs[self.cur].scroll += rows;
    }

    fn scroll_down(&mut self, rows: usize) {
        if self.thread_focused() {
            if let Some(t) = self.thread.as_mut() {
                t.scroll = t.scroll.saturating_sub(rows);
            }
            return;
        }
        let b = &mut self.bufs[self.cur];
        b.scroll = b.scroll.saturating_sub(rows);
    }

    /// Open (or close) the member panel.
    pub fn toggle_nicks(&mut self) {
        self.show_nicks = !self.show_nicks;
        self.nick_dirty = true;
    }

    /// Move the input between the channel and the open thread.
    pub fn toggle_focus(&mut self) {
        if self.thread.is_some() {
            self.focus = if self.focus == Focus::Thread { Focus::Chat } else { Focus::Thread };
        }
    }

    /// Ask for the thread rooted at `root` (in the current buffer) to open.
    pub fn request_thread(&mut self, root: MsgId) {
        self.need_thread = Some((self.current_id(), root, true));
    }

    /// Message lines of the channel pane that can be selected, top to bottom.
    fn selectable(&self) -> Vec<MsgId> {
        let i = self.cur;
        self.bufs[i]
            .lines
            .iter()
            .filter(|e| !e.raw && e.line.kind != LineKind::Notice && !self.hidden_reply(i, &e.line))
            .filter_map(|e| e.line.id)
            .collect()
    }

    /// In panel mode a reply whose thread root is loaded lives in the thread panel only.
    pub fn hidden_reply(&self, i: usize, l: &ChatLine) -> bool {
        if self.cfg.threads != crate::config::Threads::Panel || l.reply_to.is_none() {
            return false;
        }
        if matches!(l.state, LineState::Failed(_)) {
            // Keep failures visible where the user will see them.
            return false;
        }
        match (l.id, l.reply_to) {
            (Some(id), _) => self.thread_root_in(i, id).is_some_and(|r| r != id),
            // A queued reply has no id yet: hide it if its parent's thread is loaded.
            (None, Some(p)) => self.thread_root_in(i, p).is_some(),
            _ => false,
        }
    }

    /// The selected line shares a file.
    pub fn sel_has_file(&self) -> bool {
        self.sel.is_some_and(|id| self.bufs[self.cur].lines.iter().any(|e| e.line.id == Some(id) && e.line.file.is_some()))
    }

    /// Alt-↑ / Alt-↓: move the selection through the channel's messages.
    fn move_sel(&mut self, up: bool) {
        let ids = self.selectable();
        if ids.is_empty() {
            return;
        }
        let pos = self.sel.and_then(|s| ids.iter().position(|x| *x == s));
        let next = match (pos, up) {
            (None, true) => ids.len() - 1,
            (None, false) => return,
            (Some(0), true) => 0,
            (Some(p), true) => p - 1,
            (Some(p), false) if p + 1 < ids.len() => p + 1,
            (Some(_), false) => {
                self.sel = None;
                return;
            }
        };
        self.sel = Some(ids[next]);
    }

    /// Mouse: click a buffer to switch, `[reply]` to open a message's thread, a file's name
    /// to save it, a msgid to start a `/reply`, a nick to insert it, a
    /// thread root to open its thread, a search result to jump to its buffer, the
    /// `[N users]` indicator to show members; the wheel scrolls the pane under it.
    pub fn on_mouse(&mut self, m: MouseEvent) {
        let (x, y) = (m.column, m.row);
        if self.palette.is_some() {
            // Click an item to choose it; anywhere else closes the palette.
            if m.kind == MouseEventKind::Down(MouseButton::Left) {
                let hit = self.hit.palette.filter(|(r, _)| in_rect(*r, x, y));
                let chosen = hit.and_then(|(r, first)| {
                    self.palette.as_ref().and_then(|p| p.items.get(first + (y - r.y) as usize)).cloned()
                });
                self.palette = None;
                if let Some(it) = chosen {
                    self.queued_line = self.palette_choose(it.target);
                }
            } else if let Some(p) = self.palette.as_mut() {
                match m.kind {
                    MouseEventKind::ScrollUp => p.move_sel(false),
                    MouseEventKind::ScrollDown => p.move_sel(true),
                    _ => {}
                }
            }
            return;
        }
        let in_thread = self.hit.thread.as_ref().is_some_and(|p| in_rect(p.area, x, y));
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if in_thread || in_rect(self.hit.chat, x, y) => {
                // The wheel scrolls the pane it's over, whichever has the input.
                let keep = self.focus;
                if self.thread.is_some() {
                    self.focus = if in_thread { Focus::Thread } else { Focus::Chat };
                }
                if m.kind == MouseEventKind::ScrollUp {
                    self.scroll_up(WHEEL_ROWS);
                } else {
                    self.scroll_down(WHEEL_ROWS);
                }
                self.focus = keep;
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some((by, x0, x1)) = self.hit.users_btn
                    && y == by
                    && x >= x0
                    && x < x1
                {
                    self.toggle_nicks();
                } else if in_rect(self.hit.buflist, x, y) {
                    let row = (y - self.hit.buflist.y) as usize;
                    if let Some(Some(i)) = self.hit.buflist_rows.get(row).copied() {
                        self.switch_to(i);
                    }
                } else if let Some(p) = self.hit.thread.clone()
                    && in_rect(p.area, x, y)
                {
                    self.focus = Focus::Thread;
                    let row = (y - p.area.y) as usize;
                    let Some(h) = p.rows.get(row).cloned() else { return };
                    if let (Some(id), Some((x0, x1))) = (h.id, h.file_cols)
                        && (x0..x1).contains(&(x - p.area.x))
                    {
                        self.queued_line = Some(format!("/save {}", &id.to_hex()[..crate::format::ID_CHARS]));
                    } else if let (Some(id), Some(ix)) = (h.id, p.id_col_x)
                        && x >= ix
                    {
                        // In the thread, a reply goes to the thread anyway: quote it.
                        self.input = format!("/reply {} ", &id.to_hex()[..crate::format::ID_CHARS]);
                        self.cursor = self.input.chars().count();
                    } else if let Some(nick) = h.nick
                        && x >= p.nick_cols.0
                        && x < p.nick_cols.1
                    {
                        self.insert_nick(&nick);
                    }
                } else if in_rect(self.hit.chat, x, y) {
                    if self.thread.is_some() {
                        self.focus = Focus::Chat;
                    }
                    let row = (y - self.hit.chat.y) as usize;
                    let Some(h) = self.hit.chat_rows.get(row).cloned() else { return };
                    if self.search.is_some() || self.catchup.is_some() {
                        if let Some(b) = h.buffer
                            && let Some(i) = self.idx_of(&b)
                        {
                            self.switch_to(i);
                        }
                    } else if let (Some(id), Some((x0, x1))) = (h.id, h.file_cols)
                        && (x0..x1).contains(&(x - self.hit.chat.x))
                    {
                        // The file's name or save hint: save it.
                        self.sel = Some(id);
                        self.queued_line = Some(format!("/save {}", &id.to_hex()[..crate::format::ID_CHARS]));
                    } else if let (Some(id), Some(rx)) = (h.id, self.hit.reply_col_x)
                        && x >= rx
                    {
                        // `[reply]`: open the message's thread with the input on it.
                        let root = self.thread_root_in(self.cur, id).unwrap_or(id);
                        self.sel = Some(id);
                        self.request_thread(root);
                    } else if let (Some(id), Some(ix)) = (h.id, self.hit.id_col_x)
                        && x >= ix
                    {
                        self.input = format!("/reply {} ", &id.to_hex()[..crate::format::ID_CHARS]);
                        self.cursor = self.input.chars().count();
                    } else if let Some(nick) = h.nick.clone()
                        && x >= self.hit.nick_cols.0
                        && x < self.hit.nick_cols.1
                    {
                        self.insert_nick(&nick);
                    } else if let Some(root) = h.thread_root {
                        self.sel = Some(root);
                        self.request_thread(root);
                    } else if let Some(id) = h.id {
                        self.sel = Some(id);
                    }
                } else if let Some(r) = self.hit.nicklist
                    && in_rect(r, x, y)
                {
                    let row = (y - r.y) as usize;
                    if row >= 1
                        && let Some(n) = self.nicklist.get(row - 1).map(|m| m.nick.clone())
                    {
                        if self.input.is_empty() {
                            // Start a query; Enter sends it.
                            self.insert(&format!("/query {n}"));
                        } else {
                            self.insert_nick(&n);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn insert_nick(&mut self, nick: &str) {
        if self.input.is_empty() {
            self.insert(&format!("{nick}: "));
        } else {
            let sep = if self.input.ends_with(' ') { "" } else { " " };
            self.cursor = self.input.chars().count();
            self.insert(&format!("{sep}{nick} "));
        }
    }

    /// Handle a key. Returns a submitted input line (Enter) for [`App::submit`].
    pub fn on_key(&mut self, k: KeyEvent) -> Option<String> {
        if k.kind == KeyEventKind::Release {
            return None;
        }
        if self.palette.is_some() {
            return self.palette_key(k);
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let at_end = self.cursor >= self.input.chars().count();
        if !ctrl && !alt && self.input.is_empty() && self.sel.is_some() && !self.thread_focused() {
            match self.select_key(k.code) {
                SelKey::Done(line) => return line,
                SelKey::Pass => {}
            }
        }
        match k.code {
            // Ctrl-K kills to the end of the line; at the end there's nothing to kill, so it
            // opens the palette instead. Ctrl-G always does.
            KeyCode::Char('k') if ctrl && at_end => self.open_palette(""),
            KeyCode::Char('g') if ctrl => self.open_palette(""),
            KeyCode::Char('c') | KeyCode::Char('d') if ctrl => self.quit = true,
            KeyCode::Char('n') if ctrl => self.switch_to((self.cur + 1) % self.bufs.len()),
            KeyCode::Char('p') if ctrl => {
                self.switch_to((self.cur + self.bufs.len() - 1) % self.bufs.len())
            }
            // Move this channel (or network) in my sidebar.
            KeyCode::Up if alt && k.modifiers.contains(KeyModifiers::SHIFT) => return Some("/move up".into()),
            KeyCode::Down if alt && k.modifiers.contains(KeyModifiers::SHIFT) => return Some("/move down".into()),
            KeyCode::Up if alt => self.move_sel(true),
            KeyCode::Down if alt => self.move_sel(false),
            KeyCode::Right if alt => self.switch_to((self.cur + 1) % self.bufs.len()),
            KeyCode::Left if alt => self.switch_to((self.cur + self.bufs.len() - 1) % self.bufs.len()),
            KeyCode::Char('0') if alt => self.open_catchup(),
            KeyCode::Char(c) if alt && c.is_ascii_digit() => {
                self.switch_to(c.to_digit(10).unwrap() as usize);
            }
            KeyCode::Char('a') | KeyCode::Char('A') if alt => {
                if !self.next_for_you() {
                    self.info("nothing waiting for you");
                }
            }
            KeyCode::Char('<') if alt => {
                self.go_back();
            }
            KeyCode::Char('w') if alt => {
                let b = &mut self.bufs[self.cur];
                b.weather_open = !b.weather_open;
            }
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.input.chars().count(),
            KeyCode::Char('u') if ctrl => {
                let at = self.byte_at(self.cursor);
                self.input.replace_range(..at, "");
                self.cursor = 0;
            }
            KeyCode::Char('k') if ctrl => {
                let at = self.byte_at(self.cursor);
                self.input.truncate(at);
            }
            KeyCode::Char('w') if ctrl => {
                let chars: Vec<char> = self.input.chars().collect();
                let mut i = self.cursor;
                while i > 0 && chars[i - 1] == ' ' {
                    i -= 1;
                }
                while i > 0 && chars[i - 1] != ' ' {
                    i -= 1;
                }
                let (a, b) = (self.byte_at(i), self.byte_at(self.cursor));
                self.input.replace_range(a..b, "");
                self.cursor = i;
            }
            KeyCode::Char('l') if ctrl => {}
            KeyCode::Char(c) if !ctrl => {
                let at = self.byte_at(self.cursor);
                self.input.insert(at, c);
                self.cursor += 1;
                self.hist_pos = None;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let (a, b) = (self.byte_at(self.cursor - 1), self.byte_at(self.cursor));
                self.input.replace_range(a..b, "");
                self.cursor -= 1;
            }
            KeyCode::Delete if self.cursor < self.input.chars().count() => {
                let (a, b) = (self.byte_at(self.cursor), self.byte_at(self.cursor + 1));
                self.input.replace_range(a..b, "");
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.input.chars().count()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.chars().count(),
            KeyCode::Up => self.history_step(-1),
            KeyCode::Down => self.history_step(1),
            KeyCode::PageUp => self.scroll_up(self.chat_height.saturating_sub(2).max(1)),
            KeyCode::PageDown => self.scroll_down(self.chat_height.saturating_sub(2).max(1)),
            KeyCode::F(2) => self.show_ids = !self.show_ids,
            KeyCode::F(3) => self.toggle_nicks(),
            KeyCode::F(4) => self.toggle_focus(),
            // Close the innermost thing open: member panel, thread, search, selection.
            KeyCode::Esc => {
                if self.show_nicks {
                    self.show_nicks = false;
                } else if self.thread.is_some() {
                    self.thread = None;
                    self.focus = Focus::Chat;
                } else if self.search.is_some() {
                    self.search = None;
                } else if self.catchup.is_some() {
                    self.catchup = None;
                } else {
                    self.sel = None;
                }
            }
            KeyCode::Tab => {
                if !self.complete_nick() {
                    self.toggle_focus();
                }
            }
            KeyCode::Enter if self.input.trim().is_empty() && self.sel.is_some() => {
                let root = self.sel.expect("checked");
                let root = self.thread_root_in(self.cur, root).unwrap_or(root);
                self.request_thread(root);
            }
            KeyCode::Enter => {
                let line = std::mem::take(&mut self.input);
                self.cursor = 0;
                self.hist_pos = None;
                if !line.trim().is_empty() {
                    if self.history.last() != Some(&line) {
                        self.history.push(line.clone());
                    }
                    return Some(line);
                }
            }
            _ => {}
        }
        None
    }

    /// Keys while a line is selected and the input is empty (same letters as the desktop
    /// app): ↑↓ move, `r` reply in its thread, `t` open the thread, `+` react, `e` edit,
    /// `y` copy its id, `u` mark unread from it, `i` info (why: its path); on a file line
    /// `s` saves the file and `o` saves and opens it.
    fn select_key(&mut self, code: KeyCode) -> SelKey {
        let Some(id) = self.sel else { return SelKey::Pass };
        let hex = id.to_hex();
        let short = &hex[..crate::format::ID_CHARS];
        let root = self.thread_root_in(self.cur, id).unwrap_or(id);
        let prefill = |app: &mut App, s: String| {
            app.input = s;
            app.cursor = app.input.chars().count();
            app.hist_pos = None;
        };
        match code {
            KeyCode::Up => self.move_sel(true),
            KeyCode::Down => self.move_sel(false),
            KeyCode::Char('r') => {
                self.need_thread = Some((self.current_id(), root, true));
            }
            KeyCode::Char('t') => {
                self.need_thread = Some((self.current_id(), root, false));
            }
            KeyCode::Char('+') => prefill(self, format!("/react {short} ")),
            KeyCode::Char('e') => {
                let line = self.bufs[self.cur].lines.iter().find(|e| e.line.id == Some(id)).map(|e| e.line.clone());
                match line {
                    Some(l) if l.mine => prefill(self, format!("/edit {short} {}", l.text.replace('\n', " "))),
                    _ => self.error("you can only edit your own messages"),
                }
            }
            KeyCode::Char('y') => {
                if copy_to_clipboard(&hex) {
                    self.info(&format!("copied {short}… to the clipboard"));
                } else {
                    self.info(&format!("message id {hex}"));
                }
            }
            KeyCode::Char('u') => {
                self.sel = None;
                return SelKey::Done(Some(format!("/unread {short}")));
            }
            KeyCode::Char('i') => return SelKey::Done(Some(format!("/why {short}"))),
            KeyCode::Char('s') if self.sel_has_file() => return SelKey::Done(Some(format!("/save {short}"))),
            KeyCode::Char('o') if self.sel_has_file() => return SelKey::Done(Some(format!("/open {short}"))),
            KeyCode::Char(_) => {
                // Anything else starts typing.
                self.sel = None;
                return SelKey::Pass;
            }
            _ => return SelKey::Pass,
        }
        SelKey::Done(None)
    }

    fn byte_at(&self, char_idx: usize) -> usize {
        self.input.char_indices().nth(char_idx).map(|(i, _)| i).unwrap_or(self.input.len())
    }

    fn history_step(&mut self, dir: i32) {
        if self.history.is_empty() {
            return;
        }
        let next = match (self.hist_pos, dir) {
            (None, -1) => {
                self.hist_stash = self.input.clone();
                Some(self.history.len() - 1)
            }
            (None, _) => return,
            (Some(0), -1) => Some(0),
            (Some(p), -1) => Some(p - 1),
            (Some(p), _) if p + 1 < self.history.len() => Some(p + 1),
            (Some(_), _) => None,
        };
        self.hist_pos = next;
        self.input = match next {
            Some(p) => self.history[p].clone(),
            None => std::mem::take(&mut self.hist_stash),
        };
        self.cursor = self.input.chars().count();
    }

    /// Tab: complete the nick before the cursor. False if there's no word to complete
    /// (then Tab moves the input between channel and thread instead).
    fn complete_nick(&mut self) -> bool {
        let at = self.byte_at(self.cursor);
        let before = &self.input[..at];
        let start = before.rfind(' ').map(|i| i + 1).unwrap_or(0);
        let prefix = before[start..].to_lowercase();
        if prefix.is_empty() {
            return false;
        }
        // `/cat` → `/catchup `: a command name at the start of the line.
        if start == 0
            && let Some(p) = prefix.strip_prefix('/')
        {
            if let Some((name, _)) = command::HELP.iter().find(|(n, _)| n.starts_with(p)) {
                let repl = format!("/{name} ");
                self.input.replace_range(..at, &repl);
                self.cursor = repl.chars().count();
            }
            return true;
        }
        if let Some(m) = self.nicklist.iter().find(|m| !m.is_me && m.nick.to_lowercase().starts_with(&prefix)) {
            let suffix = if start == 0 { ": " } else { " " };
            let repl = format!("{}{suffix}", m.nick);
            self.input.replace_range(start..at, &repl);
            self.cursor = self.input[..start + repl.len()].chars().count();
        }
        true
    }

    // ------------------------------------------------------------------ palette

    /// Open the command palette (Ctrl-K), optionally with a query typed in.
    pub fn open_palette(&mut self, query: &str) {
        let mut p = Palette::new(query);
        if let Some(old) = self.palette.take() {
            p.people = old.people;
            p.listed = old.listed;
        }
        self.palette = Some(p);
        self.need_people = true;
        self.refresh_palette();
    }

    fn refresh_palette(&mut self) {
        let Some(mut p) = self.palette.take() else { return };
        let nets = &self.nets;
        let name = |n: NetworkId| nets.iter().find(|x| x.id == n).map(|x| x.name.clone()).unwrap_or_default();
        p.items = palette::items(&self.bufs, &p.people, &p.listed, name, &p.query);
        p.sel = p.sel.min(p.items.len().saturating_sub(1));
        self.palette = Some(p);
    }

    /// Keys while the palette is open. Returns a line to submit, like [`App::on_key`].
    fn palette_key(&mut self, k: KeyEvent) -> Option<String> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let p = self.palette.as_mut()?;
        match k.code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Esc => self.palette = None,
            KeyCode::Char('k') | KeyCode::Char('g') if ctrl => self.palette = None,
            KeyCode::Enter => {
                let it = p.selected().cloned();
                self.palette = None;
                return it.and_then(|it| self.palette_choose(it.target));
            }
            KeyCode::Up => p.move_sel(false),
            KeyCode::Char('p') if ctrl => p.move_sel(false),
            KeyCode::Down | KeyCode::Tab => p.move_sel(true),
            KeyCode::Char('n') if ctrl => p.move_sel(true),
            KeyCode::BackTab => p.move_sel(false),
            KeyCode::Char('u') if ctrl => {
                p.query.clear();
                p.sel = 0;
                self.refresh_palette();
            }
            KeyCode::Backspace if p.query.is_empty() => self.palette = None,
            KeyCode::Backspace => {
                p.query.pop();
                p.sel = 0;
                self.refresh_palette();
            }
            KeyCode::Char(c) if !ctrl => {
                p.query.push(c);
                p.sel = 0;
                self.refresh_palette();
            }
            _ => {}
        }
        None
    }

    /// Act on a palette choice. Returns a line to submit, if it runs a command.
    fn palette_choose(&mut self, t: palette::Target) -> Option<String> {
        match t {
            palette::Target::Buffer(id) => {
                if let Some(i) = self.idx_of(&id) {
                    self.switch_to(i);
                }
                None
            }
            palette::Target::Person { network, nick } => {
                // `/query` opens it on the current network: go to that one first.
                let i = self.view_for(&BufferId::Network(network));
                self.switch_to(i);
                Some(format!("/query {nick}"))
            }
            palette::Target::Join { network, name } => {
                let i = self.view_for(&BufferId::Network(network));
                self.switch_to(i);
                Some(format!("/join {name}"))
            }
            palette::Target::Command { line, run: true } => Some(line),
            palette::Target::Command { line, run: false } => {
                self.input = line;
                self.cursor = self.input.chars().count();
                self.hist_pos = None;
                None
            }
        }
    }

    /// A line chosen with the mouse (clicks can't return one): the loop submits it.
    pub fn take_queued_line(&mut self) -> Option<String> {
        self.queued_line.take()
    }

    // ------------------------------------------------------------------ commands

    /// Execute an input line. Errors are shown in the current buffer.
    pub async fn submit(&mut self, input: &str) {
        // TUI-only commands first (not part of the shared parser).
        if let Some(args) = input.strip_prefix("/set").filter(|r| r.is_empty() || r.starts_with(' ')) {
            self.set(args.trim());
            return;
        }
        let word = |name: &str| {
            input
                .strip_prefix(name)
                .filter(|r| r.is_empty() || r.starts_with(' '))
                .map(|r| r.trim().to_string())
        };
        if let Some(args) = word("/retry") {
            let only = if args.is_empty() {
                None
            } else if args.chars().all(|c| c.is_ascii_hexdigit()) {
                let r = match self.need_chat() {
                    Ok(b) => self.backend.resolve_msgid(&b, &args).await,
                    Err(e) => Err(e),
                };
                match r {
                    Ok(id) => Some(id),
                    Err(e) => return self.report(&e),
                }
            } else {
                return self.error("usage: /retry [msgid]   (resend failed messages, and try offline servers now)");
            };
            match self.retry(only).await {
                Ok(0) => self.info("nothing failed; checking offline servers now"),
                Ok(n) => self.info(&format!("sending {n} failed message(s) again")),
                Err(e) => self.report(&e),
            }
            return;
        }
        if let Some(args) = word("/discard") {
            let all = match args.as_str() {
                "" => false,
                "all" => true,
                prefix if prefix.chars().all(|c| c.is_ascii_hexdigit()) => {
                    // One queued message by msgid prefix.
                    let r = match self.need_chat() {
                        Ok(b) => match self.backend.resolve_msgid(&b, prefix).await {
                            Ok(id) => self.backend.discard_pending(id).await,
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(e),
                    };
                    match r {
                        Ok(()) => self.info(&format!("discarded {prefix}")),
                        Err(e) => self.report(&e),
                    }
                    return;
                }
                _ => {
                    return self.error("usage: /discard [all | <msgid>]   (drop failed messages; all = queued ones too)");
                }
            };
            match self.discard(all).await {
                Ok(n) => self.info(&format!("discarded {n} message(s)")),
                Err(e) => self.report(&e),
            }
            return;
        }
        if let Some(args) = word("/fake") {
            let on = match args.as_str() {
                "offline" => true,
                "online" => false,
                _ => return self.error("usage: /fake offline | online"),
            };
            if !self.backend.simulate_offline(on) {
                self.error("/fake only works with rainshadow --fake");
            }
            return;
        }
        match command::parse(input) {
            Ok(cmd) => {
                if let Err(e) = self.exec(cmd).await {
                    self.report(&e);
                }
            }
            Err(msg) if msg.is_empty() => {}
            Err(msg) => self.error(&msg),
        }
    }

    /// Everyone but me who can read buffer `b`, most recent speakers first.
    async fn readers(&self, b: &BufferId) -> Vec<String> {
        let ms = if *b == self.current_id() && !self.nick_dirty && !self.nicklist.is_empty() {
            self.nicklist.clone()
        } else {
            self.backend.names(b).await.unwrap_or_default()
        };
        let mut nicks: Vec<String> = ms.into_iter().filter(|m| !m.is_me).map(|m| one_line(&m.nick)).collect();
        let recent = self.idx_of(b).map(|i| recent_speakers(&self.bufs[i].lines)).unwrap_or_default();
        nicks.sort_by_key(|n| (recent.iter().position(|r| r == n).unwrap_or(usize::MAX), n.to_lowercase()));
        nicks
    }

    /// The server a buffer's network uses and its retention in days.
    async fn server_facts(&self, b: &BufferId) -> (String, u64) {
        let url = self.server_of(b).unwrap_or_default();
        let ttl = self.backend.servers().await.into_iter().find(|s| s.url == url).map(|s| s.ttl_secs / 86_400).unwrap_or(14);
        (if url.is_empty() { "the server".into() } else { host_of(&url) }, ttl)
    }

    /// `/privacy [server|network|here]`: who can see what, as text. Bare: this buffer.
    async fn privacy(&mut self, topic: Option<command::PrivacyTopic>) {
        use command::PrivacyTopic;
        let b = self.current_id();
        let net = b.network().and_then(|n| self.net_info(n)).map(|n| one_line(&n.name));
        let lines = match (topic, net) {
            (Some(PrivacyTopic::Server), _) => {
                let (host, ttl) = self.server_facts(&b).await;
                crate::trust::server(&host, ttl)
            }
            (Some(PrivacyTopic::Network), Some(net)) => crate::trust::network(&net),
            (Some(PrivacyTopic::Here), _) => crate::trust::this_machine(self.store.encrypted(), &self.store.dir_text()),
            (None, Some(net)) => {
                let info = &self.current().info;
                let kind = match &b {
                    BufferId::Query { .. } => crate::trust::Kind::Direct,
                    BufferId::Network(_) => crate::trust::Kind::Network,
                    _ if info.closed => crate::trust::Kind::Secret,
                    _ if info.invite_only => crate::trust::Kind::InviteOnly,
                    _ => crate::trust::Kind::Open,
                };
                let title = one_line(&info.title);
                let readers = self.readers(&b).await;
                crate::trust::here(kind, &title, &net, &readers)
            }
            (None | Some(PrivacyTopic::Network), None) => {
                return self.info("this is the status buffer: /privacy server or /privacy here, or switch to a network, channel or DM");
            }
        };
        let mut it = lines.into_iter();
        if let Some(head) = it.next() {
            self.push_local(None, "==", &head, false);
        }
        for l in it {
            self.info(&l);
        }
    }

    /// `/why <msgid>`: the path a message took (C21).
    async fn why(&mut self, prefix: &str) -> Result<(), ClientError> {
        let b = self.need_chat()?;
        let id = self.backend.resolve_msgid(&b, prefix).await?;
        let p = self.backend.message_path(&b, id).await?;
        let fmt = |ms: u64| crate::format::fmt_time(ms, self.tz_offset_secs, "%d %b %H:%M");
        let sealed = p.sent_ms.map(fmt);
        let until = fmt(p.held_until_ms);
        let clean = |v: &[String]| v.iter().map(|n| one_line(n)).collect::<Vec<_>>();
        let sealed_for = match &p.sealed_for {
            SealedFor::Recorded(v) => SealedFor::Recorded(clean(v)),
            SealedFor::Estimated { names, changes } => SealedFor::Estimated { names: clean(names), changes: *changes },
            other => other.clone(),
        };
        self.push_local(None, "==", &format!("why {}", &id.to_hex()[..crate::format::ID_CHARS]), false);
        let state = match &p.state {
            LineState::Pending => Some("  queued: it waits here until the server is back, then goes out".to_string()),
            LineState::Failed(why) => Some(format!("  not sent: {} (/retry or /discard)", one_line(why))),
            LineState::Sent => None,
        };
        if let Some(st) = state {
            self.info(&st);
        }
        let lines = crate::trust::why(p.mine, &sealed_for, &host_of(&p.server_url), p.ttl_secs / 86_400, sealed.as_deref(), &until);
        for l in lines {
            self.info(&l);
        }
        Ok(())
    }

    /// `/follow [msgid]` / `/unfollow [msgid]`: the named line's thread, else the open
    /// thread, else the selected line's.
    async fn follow(&mut self, prefix: Option<String>, on: bool) -> Result<(), ClientError> {
        let b = self.need_chat()?;
        let id = match prefix {
            Some(p) => self.backend.resolve_msgid(&b, &p).await?,
            None => match (self.thread.as_ref(), self.sel) {
                (Some(t), _) => t.root,
                (None, Some(s)) => s,
                (None, None) => {
                    return Err(ClientError::Invalid(
                        "/follow <msgid>, or open a thread (or select a line with Alt-↑) first".into(),
                    ));
                }
            },
        };
        let t = self.backend.follow_thread(&b, id, on).await?;
        self.threads_dirty = true;
        self.followed_dirty = true;
        let short = &t.root.to_hex()[..crate::format::ID_CHARS];
        if on {
            self.info(&format!("following the thread {short}: new replies are for you (on this machine only; /unfollow stops)"));
        } else {
            self.info(&format!("stopped following the thread {short}"));
        }
        Ok(())
    }

    /// `/highlight [list] | add <word> | del <word>` on the current network.
    async fn highlight(&mut self, op: Option<(String, bool)>) -> Result<(), ClientError> {
        let net = self.need_net()?;
        let name = self.net_info(net).map(|n| one_line(&n.name)).unwrap_or_default();
        let words = match &op {
            Some((w, add)) => self.backend.set_highlight(net, w, *add).await?,
            None => self.backend.highlights(net).await?,
        };
        self.highlights_dirty = true;
        if let Some((w, add)) = op {
            let did = if add { "added" } else { "removed" };
            self.info(&format!("{did} “{}”; lines with it count as mentions on {name}", one_line(&w)));
        }
        if words.is_empty() {
            self.info(&format!("no highlight words on {name}; /highlight add <word>"));
        } else {
            let shown: Vec<String> = words.iter().map(|w| one_line(w)).collect();
            self.info(&format!("highlight words on {name}: {} (on this machine only)", shown.join(", ")));
        }
        Ok(())
    }

    /// `/network invite [note]`: a link, the steps from here, and my fingerprint to read out.
    async fn network_invite(&mut self, note: Option<String>) -> Result<(), ClientError> {
        let net = self.need_net()?;
        let note = note.filter(|n| !n.trim().is_empty());
        let link = self.backend.create_invite_with_note(net, note.as_deref()).await?;
        let who = note.as_deref().map(|n| format!(" for {}", one_line(n))).unwrap_or_default();
        self.push_local(None, "==", &format!("invite{who}: five steps"), false);
        // The link wraps in the chat pane, so selecting it in the terminal picks up pane
        // borders. The clipboard is the primary path; the printed copy is a fallback.
        let copied = copy_to_clipboard(&link);
        for l in crate::trust::invite_steps(1) {
            self.info(&l);
        }
        if copied {
            self.info("the link is on your clipboard (don't select it below; just paste it). Over SSH that needs");
            self.info("  OSC 52 (iTerm2, Ghostty, WezTerm, kitty; not Terminal.app). It stays there: copy something else once sent.");
        }
        self.info("they run:  /network join <link> <nick>   (on a Mac, /network join <nick> reads the clipboard)");
        self.info("single-use; keep this client running until they're admitted. /network invites lists yours.");
        if let Some(n) = self.net_info(net) {
            let fp = crate::trust::fp_groups(&n.my_fingerprint.to_hex());
            self.info(&format!("read this out loud when they ask; it's your fingerprint:  {fp}"));
        }
        if note.is_some() {
            self.info("the note stays on this machine; it isn't in the link and nobody else sees it");
        }
        self.info(&link);
        Ok(())
    }

    /// `/set`, `/set <key>`, `/set <key> <value>`.
    fn set(&mut self, args: &str) {
        let (key, value) = match args.split_once(char::is_whitespace) {
            Some((k, v)) => (k, v.trim()),
            None => (args, ""),
        };
        if key.is_empty() {
            let where_ = self.store.conf_path().map(|p| p.display().to_string()).unwrap_or_else(|| "in memory".into());
            self.info(&format!("settings ({where_}):"));
            for (k, d) in config::KEYS {
                let v = self.cfg.get(k).unwrap_or_default();
                self.info(&format!("  {k:<11} = {v:<10}  {d}"));
            }
            self.info("change one with /set <key> <value>");
            return;
        }
        if value.is_empty() {
            match self.cfg.get(key) {
                Some(v) => self.info(&format!("{key} = {v}  ({})", config::describe(key))),
                None => self.error(&format!("unknown setting {key:?}; /set lists them")),
            }
            return;
        }
        let was_mouse = self.cfg.mouse;
        match self.cfg.set(key, value) {
            Ok(v) => {
                if key == "ids" {
                    self.show_ids = self.cfg.ids;
                }
                crate::theme::set_light(self.cfg.light);
                if self.cfg.mouse != was_mouse {
                    self.mouse_changed = Some(self.cfg.mouse);
                }
                match self.store.save(&self.cfg) {
                    Ok(()) => self.info(&format!("{key} = {v} (saved)")),
                    Err(e) => self.error(&format!("{key} = {v}, but saving failed: {e}")),
                }
            }
            Err(e) => self.error(&e),
        }
    }

    fn need_net(&self) -> Result<NetworkId, ClientError> {
        self.cur_net().ok_or_else(|| {
            ClientError::Invalid(
                "no network; /network create <creation link> <name>, or /network join <link> <nick>".into(),
            )
        })
    }

    /// Bare `/dev` (SPEC §10.1): everything dev mode knows about `net`, then the server's
    /// view of its write key. Remote strings (names, nicks, titles) are sanitized.
    async fn dev_dump(&mut self, net: NetworkId) -> Result<(), ClientError> {
        let d = self.backend.dev_info(net).await?;
        let now = now_ms();
        self.dev.insert(net, (now, d.clone()));
        self.push_local(None, "==", &format!("dev: {}", one_line(&d.name)), false);
        self.info(&format!("  network id   {}", d.network_id));
        self.info(&format!("  server       {}  network {}", d.server_url, d.server_network));
        self.info(&format!("  generation   {}  epoch {}", d.generation, d.epoch));
        let reg = if d.key_registered { "registered" } else { "registration pending" };
        let key = if d.write_key_id.is_empty() { "(none yet)" } else { d.write_key_id.as_str() };
        self.info(&format!("  write key    {key}  {reg}"));
        self.info(&format!("  me           member {}  fp {}", d.my_member, d.my_fingerprint));
        self.info(&format!("  net mailbox  {}", dev_box(&d.network_mailbox)));
        if let Some(m) = &d.prev_network_mailbox {
            self.info(&format!("    previous   {}", dev_box(m)));
        }
        let none = "(none)".to_string();
        self.info(&format!("  welcome      {}", d.welcome_inbox.as_ref().map(dev_box).unwrap_or_else(|| none.clone())));
        if let Some(m) = &d.prev_welcome_inbox {
            self.info(&format!("    previous   {}", dev_box(m)));
        }
        self.info(&format!("  kp store     {}", d.kp_store.as_ref().map(dev_box).unwrap_or(none)));
        self.info(&format!("  invites ({}):", d.invites.len()));
        for i in &d.invites {
            let expiry = if i.expires_ms > now {
                // `ago` measured the other way round: from now until the expiry.
                format!("expires in {}", ago(now, i.expires_ms))
            } else {
                "expired".into()
            };
            self.info(&format!("    {}  mailbox {}  made {} ago  {expiry}", i.id, i.mailbox, ago(i.created_ms, now)));
        }
        self.info(&format!("  members ({}):", d.members.len()));
        for m in &d.members {
            let op = if m.op { "@" } else { "" };
            let me = if m.me { "  (me)" } else { "" };
            let nick = format!("{op}{}", one_line(&m.nick));
            self.info(&format!("    {nick:<14} member {}  fp {}{me}", m.member, m.fingerprint));
        }
        self.info(&format!("  channels and queries ({}):", d.groups.len()));
        for g in &d.groups {
            self.info(&format!(
                "    {}  {}  gid {}  epoch {}  {} members",
                one_line(&g.title),
                g.kind,
                g.group_id,
                g.epoch,
                g.members
            ));
            self.info(&format!("      mailbox    {}", dev_box(&g.mailbox)));
            if let Some(m) = &g.prev_mailbox {
                self.info(&format!("      previous   {}", dev_box(m)));
            }
            if let Some(m) = &g.join_slot {
                self.info(&format!("      join slot  {}", dev_box(m)));
            }
        }
        match self.backend.dev_check_key(net).await {
            Ok(k) => {
                let state = if k.valid { "valid" } else { "not valid" };
                let exp = match k.expires_in {
                    Some(0) => ", already replaced".to_string(),
                    Some(s) => format!(", replaced: stops writing in {s}s"),
                    None => String::new(),
                };
                self.info(&format!("  server says  write key {state}{exp}"));
            }
            Err(e) => self.error(&format!("  server key check failed: {e}")),
        }
        Ok(())
    }

    /// The buffer that message-addressing commands apply to (thread view → its channel).
    fn target_buffer(&self) -> BufferId {
        self.thread.as_ref().map(|t| t.buffer.clone()).unwrap_or_else(|| self.current_id())
    }

    /// Typing replies to the open thread when it has the input.
    fn thread_reply_to(&self) -> Option<MsgId> {
        if self.thread_focused() { self.thread.as_ref().map(|t| t.root) } else { None }
    }

    /// The current buffer, if it's a channel.
    fn need_channel(&self, cmd: &str) -> Result<BufferId, ClientError> {
        match self.current_id() {
            b @ BufferId::Channel { .. } => Ok(b),
            _ => Err(ClientError::Invalid(format!("{cmd} works in channels"))),
        }
    }

    /// The file line `/save` and `/open` act on: the one named by `prefix`, else the
    /// selected line's, else the newest in the current buffer.
    async fn file_target(&self, b: &BufferId, prefix: Option<String>) -> Result<MsgId, ClientError> {
        if let Some(p) = prefix {
            return self.backend.resolve_msgid(b, &p).await;
        }
        let lines = &self.bufs[self.cur].lines;
        let has_file = |id: MsgId| lines.iter().any(|e| e.line.id == Some(id) && e.line.file.is_some());
        if let Some(id) = self.sel.filter(|id| has_file(*id)) {
            return Ok(id);
        }
        lines
            .iter()
            .rev()
            .find_map(|e| e.line.file.as_ref().and(e.line.id))
            .ok_or_else(|| ClientError::Invalid("no file in here to save; /save <msgid> names one".into()))
    }

    /// Paths of the files saved this session, as shown (`~/…`) and as `file://` URLs.
    pub fn saved_links(&self) -> Vec<(String, String)> {
        let Ok(m) = self.saved.lock() else { return vec![] };
        // Only files `/open` would open: a ⌘-click on the link hands the path to the
        // terminal's URL handler, outside this client's policy.
        m.values()
            .filter(|p| openable(p))
            .map(|p| (tilde(p), file_url(&std::path::absolute(p).unwrap_or_else(|_| p.clone()))))
            .collect()
    }

    /// Where this session saved a line's file, if it's still there.
    pub fn saved_copy(&self, id: MsgId) -> Option<PathBuf> {
        self.saved.lock().ok()?.get(&id).filter(|p| p.is_file()).cloned()
    }

    /// Save a line's file (to `dest`, else the Downloads folder) as a task that reports
    /// `saved <path>`; with `open`, then open it with the OS's default app. A file already
    /// saved this session isn't saved again unless `dest` asks for another copy.
    fn save_file(&mut self, b: BufferId, id: MsgId, dest: Option<PathBuf>, open: bool) {
        let opener = self.opener.clone();
        let open_it = move |p: &Path| -> Result<String, String> {
            let shown = tilde(p);
            if !openable(p) {
                return Err(format!("saved {shown}; not opening that kind of file from here (it could run something)"));
            }
            opener(p).map(|()| format!("opening {shown}")).map_err(|e| format!("saved {shown}, but couldn't open it: {e}"))
        };
        if dest.is_none()
            && let Some(p) = self.saved_copy(id)
        {
            let r = if open { open_it(&p) } else { Ok(format!("saved {} (already)", tilde(&p))) };
            self.on_job(r);
            return;
        }
        let dest = dest.or_else(|| self.save_dir.clone()).unwrap_or_else(downloads_dir);
        let (be, tx, saved) = (self.backend.clone(), self.jobs_tx.clone(), self.saved.clone());
        tokio::spawn(async move {
            let r = match be.save_file(&b, id, &dest).await {
                Ok(p) => {
                    if let Ok(mut m) = saved.lock() {
                        m.insert(id, p.clone());
                    }
                    if open {
                        // Report the save first; the opener's outcome follows.
                        let _ = tx.send(Ok(format!("saved {}", tilde(&p))));
                        open_it(&p)
                    } else {
                        Ok(format!("saved {}", tilde(&p)))
                    }
                }
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(r);
        });
    }

    fn need_chat(&self) -> Result<BufferId, ClientError> {
        match self.target_buffer() {
            BufferId::Status => Err(ClientError::Invalid(
                "this is the status buffer; switch to a network, channel or query (Ctrl-N)".into(),
            )),
            b => Ok(b),
        }
    }

    /// The channel a command names (`#chan` or `#chan~tag`, resolved among mine: a channel
    /// is its group, never its name), or the current one.
    async fn chan_target(&self, net: NetworkId, channel: Option<String>, usage: &str) -> Result<BufferId, ClientError> {
        match channel {
            Some(name) => self.backend.resolve_channel(net, &name).await,
            None => match self.target_buffer() {
                b @ BufferId::Channel { .. } => Ok(b),
                _ => Err(ClientError::Invalid(format!("{usage} (or run it in the channel)"))),
            },
        }
    }

    async fn exec(&mut self, cmd: Command) -> Result<(), ClientError> {
        let be = self.backend.clone();
        match cmd {
            Command::Say(text) => {
                if self.target_buffer() == BufferId::Status && text.contains("/create?") {
                    return Err(ClientError::Invalid(
                        "that looks like a creation link; create the network with:  /network create <link> <name>".into(),
                    ));
                }
                if self.target_buffer() == BufferId::Status && text.contains("rainshadow://") {
                    return Err(ClientError::Invalid(
                        "that looks like an invite link; join with:  /network join <link> <nick>".into(),
                    ));
                }
                let b = self.need_chat()?;
                let reply_to = self.thread_reply_to();
                be.send(&b, &text, reply_to).await?;
            }
            Command::Me(text) => {
                let b = self.need_chat()?;
                let reply_to = self.thread_reply_to();
                be.send_action(&b, &text, reply_to).await?;
            }
            Command::ServerList => {
                let servers = be.servers().await;
                if servers.is_empty() {
                    self.info("no servers yet; they come with a creation link (/network create) or an invite link (/network join)");
                }
                for s in servers {
                    let state = if self.offline.contains(&s.url) { "  (unreachable)" } else { "" };
                    let version = s.version.as_deref().unwrap_or("unknown");
                    self.info(&format!("server {}  ttl {}d  version {version}{state}", s.url, s.ttl_secs / 86400));
                }
            }
            Command::ServerMove { from, to, force } => {
                let n = be.move_server(&from, &to, force).await?;
                self.info(&format!("{n} network(s) now use {to}"));
                self.nets = be.networks().await;
            }
            Command::NetworkCreate { link, name, nick } => {
                let link = match link {
                    Some(l) => l,
                    None => match read_clipboard().filter(|c| c.contains("rainshadow://") && c.contains("/create?")) {
                        Some(c) => command::clean_link(&c),
                        None => {
                            return Err(ClientError::Invalid(
                                "no creation link on the clipboard; use /network create <creation link> <name> \
                                 (the server's owner makes one with: rainshadow-server ticket)"
                                    .into(),
                            ));
                        }
                    },
                };
                let nick = nick.unwrap_or_else(|| self.default_nick.clone());
                let id = be.create_network(&link, &name, &nick).await?;
                self.nets = be.networks().await;
                self.pending_switch = Some(BufferId::Network(id));
                if let Some(i) = self.idx_of(&BufferId::Network(id)) {
                    self.pending_switch = None;
                    self.switch_to(i);
                }
                self.info(&format!("network {name} created; /network invite to bring people in"));
            }
            Command::NetworkInvite => self.network_invite(None).await?,
            Command::NetworkJoin { link, nick } => {
                let link = match link {
                    Some(l) => l,
                    None => match read_clipboard().filter(|c| c.contains("rainshadow://")) {
                        Some(c) => command::clean_link(&c),
                        None => {
                            return Err(ClientError::Invalid(
                                "no rainshadow:// link on the clipboard; use /network join <link> <nick>".into(),
                            ));
                        }
                    },
                };
                be.join_network(&link, &nick).await.map_err(|e| match e {
                    ClientError::Proto(_) => ClientError::Invalid(format!(
                        "{e} (the invite link looks incomplete or mangled; ask for it again and paste it whole: /network join <link> <nick>)"
                    )),
                    e => e,
                })?;
                self.awaiting_join = true;
                self.info("join request left on the server; waiting for an op's client to admit you… (/network pending)");
            }
            Command::NetworkList => {
                let nets = be.networks().await;
                if nets.is_empty() {
                    self.info("no networks");
                }
                for n in nets {
                    let op = if n.i_am_op { "@" } else { "" };
                    self.info(&format!(
                        "{}  as {op}{}  ({} members, {})",
                        n.name, n.my_nick, n.member_count, n.server_url
                    ));
                }
            }
            Command::NetworkLeave { key } => {
                let net = self.need_net()?;
                let name = self.net_info(net).map(|n| n.name.clone()).unwrap_or_else(|| net.to_string());
                let now = now_ms();
                match self.leave_armed {
                    Some((n, t)) if n == net && now.saturating_sub(t) < LEAVE_CONFIRM_MS => {
                        self.leave_armed = None;
                        be.leave_network(net, key.as_deref()).await.map_err(|e| match e {
                            ClientError::RecoveryKeyRequired(t) => ClientError::Invalid(format!(
                                "{t}: /network leave --key <your recovery key>"
                            )),
                            e => e,
                        })?;
                    }
                    _ => {
                        self.leave_armed = Some((net, now));
                        self.info(&format!(
                            "this leaves {name} on all your devices: you're removed from every channel and query in it, and its local history is deleted (/device remove takes just one device off)."
                        ));
                        self.info("run /network leave again within 30 seconds to confirm.");
                    }
                }
            }
            Command::NetworkPending => {
                let pj = be.pending_joins().await;
                if pj.is_empty() {
                    self.info("no joins waiting for an inviter");
                } else {
                    let now = now_ms();
                    self.info(&format!("{} join(s) waiting for the inviter to admit you:", pj.len()));
                    for p in pj {
                        self.info(&format!(
                            "  {}  as {:<12} {}  inviter {}  waiting {}",
                            p.id,
                            p.nick,
                            p.server_url,
                            p.inviter_fingerprint.grouped(),
                            ago(p.since_ms, now)
                        ));
                        if let Some(code) = &p.link_code {
                            self.info(&format!("    type /device confirm {code} on your other device"));
                        }
                    }
                    self.info("stop waiting with /network cancel <id>");
                }
            }
            Command::NetworkCancel(id) => {
                be.cancel_join(&id).await?;
                self.info(&format!("stopped waiting on join {id}"));
            }
            Command::NetworkInvites => {
                let net = self.need_net()?;
                let inv = be.invites(net).await?;
                if inv.is_empty() {
                    self.info("you haven't made any invites here; /network invite makes one");
                } else {
                    let now = now_ms();
                    self.info("invites you made on this network:");
                    for i in inv {
                        let state = if i.used { "used" } else { "open" };
                        let note = i.note.as_deref().map(|n| format!("  for {}", one_line(n))).unwrap_or_default();
                        self.info(&format!("  {}  {state:<4}  made {} ago{note}", i.id, ago(i.created_ms, now)));
                    }
                    self.info("stop an open one with /network revoke <id>");
                }
            }
            Command::NetworkKick { nick, reason } => {
                let net = self.need_net()?;
                be.kick_from_network(net, &nick, reason.as_deref()).await?;
            }
            Command::DeviceLink => {
                let net = self.need_net()?;
                let link = be.create_device_link(net).await?;
                let copied = copy_to_clipboard(&link);
                self.push_local(None, "==", "add another device as you", false);
                self.info("on the new device, run:  /device add <link>   (on a Mac, /device add reads the clipboard)");
                self.info("single-use, good for 30 minutes; keep this client running until the new device is in.");
                self.info("the new device then shows a 6-digit code: type /device confirm <code> here to let it in.");
                self.info("it joins as you, gets your channels and direct messages, and the last 7 days of history.");
                if copied {
                    self.info("the link is on your clipboard (don't select it below; just paste it).");
                }
                self.info("paste it only between your own devices, and confirm only the code your new device shows.");
                if let Some(n) = self.net_info(net) {
                    let fp = crate::trust::fp_groups(&n.my_fingerprint.to_hex());
                    self.info(&format!("the new device should show this device's fingerprint:  {fp}"));
                }
                self.info(&link);
            }
            Command::DeviceAdd(link) => {
                let link = match link {
                    Some(l) => l,
                    None => match read_clipboard().filter(|c| c.contains("rainshadow://")) {
                        Some(c) => command::clean_link(&c),
                        None => {
                            return Err(ClientError::Invalid(
                                "no rainshadow:// link on the clipboard; use /device add <link>".into(),
                            ));
                        }
                    },
                };
                be.add_device(&link).await?;
                self.awaiting_join = true;
                self.info("device request left on the server; your other device answers with a code to type there… (/network pending)");
            }
            Command::DeviceConfirm(code) => {
                let net = be.confirm_device_link(&code).await?;
                let name = self.net_info(net).map(|n| one_line(&n.name)).unwrap_or_default();
                self.info(&format!("adding the device that showed {code} to you on {name}; it joins in a moment"));
            }
            Command::DeviceList => {
                let net = self.need_net()?;
                let devs = be.devices(net).await?;
                self.info(&format!("your devices here ({}):", devs.len()));
                for d in devs {
                    let this = if d.this_device { "  (this device)" } else { "" };
                    let fp = crate::trust::fp_groups(&d.fingerprint.to_hex());
                    self.info(&format!("  {:<24} {fp}{this}", one_line(&d.name)));
                }
                self.info("add one with /device link; take one off with /device remove <name or fingerprint>");
            }
            Command::DeviceRemove { target, key } => {
                let net = self.need_net()?;
                be.remove_device(net, &target, key.as_deref()).await.map_err(|e| match e {
                    ClientError::RecoveryKeyRequired(t) => ClientError::Invalid(format!(
                        "{t}: /device remove {target} --key <your recovery key>"
                    )),
                    e => e,
                })?;
                self.info("device removed; members' apps take it out of your channels within seconds");
            }
            Command::NetworkRecover { link, nick, key } => {
                let link = match link {
                    Some(l) => l,
                    None => match read_clipboard().filter(|c| c.contains("rainshadow://")) {
                        Some(c) => command::clean_link(&c),
                        None => {
                            return Err(ClientError::Invalid(
                                "no rainshadow:// link on the clipboard; use /network recover <link> <nick> --key <recovery key>".into(),
                            ));
                        }
                    },
                };
                be.recover_network(&link, key.as_deref(), &nick).await.map_err(|e| match e {
                    ClientError::RecoveryKeyRequired(t) => ClientError::Invalid(format!(
                        "{t}: /network recover <link> {nick} --key <your recovery key>"
                    )),
                    e => e,
                })?;
                self.awaiting_join = true;
                self.info("recovery request left on the server; waiting for the device that made the link to admit you… (/network pending)");
                self.info("every other device of yours on that network is removed when it does.");
            }
            Command::RecoverySetup => {
                let key = be.recovery_setup().await?;
                self.show_recovery_key(&key, false);
            }
            Command::RecoveryRotate { key } => {
                let Some(old) = key else {
                    return Err(ClientError::Invalid(
                        "rotating takes the current key: /recovery rotate --key <your current recovery key>".into(),
                    ));
                };
                let key = be.recovery_rotate(&old).await?;
                self.show_recovery_key(&key, true);
            }
            Command::RecoveryStatus => {
                let s = be.recovery_status().await?;
                if !s.set_up {
                    self.info("no recovery key yet: /recovery setup makes one (shown once; write it down).");
                    self.info("it takes your identity back if every device is lost, and, with gating on, keeps a stolen device from removing the others.");
                } else {
                    self.info(&format!(
                        "recovery key set up{}; new networks: removing a device {} the key{}",
                        s.set_up_ms.map(|ms| format!(" {} ago", ago(ms, now_ms()))).unwrap_or_default(),
                        if s.gating { "takes" } else { "doesn't take" },
                        if s.key_cached { "; the key is held in memory for a few minutes (/recovery forget)" } else { "" },
                    ));
                }
                for n in s.networks {
                    let state = if n.bound {
                        format!("protected{}", if n.gating { ", removing a device takes the key" } else { "" })
                    } else if !n.waiting_on.is_empty() {
                        format!("not yet: {} run{} an older rainshadow", n.waiting_on.join(", "), if n.waiting_on.len() == 1 { "s" } else { "" })
                    } else if s.set_up {
                        "binding on the next pass".into()
                    } else {
                        "no key".into()
                    };
                    self.info(&format!("  {:<24} {state}", one_line(&n.name)));
                }
            }
            Command::RecoveryGating { on, key } => {
                be.set_recovery_gating(on, key.as_deref()).await.map_err(|e| match e {
                    ClientError::RecoveryKeyRequired(t) => ClientError::Invalid(format!(
                        "{t}: /recovery gating {} --key <your recovery key>",
                        if on { "on" } else { "off" }
                    )),
                    e => e,
                })?;
                self.info(if on {
                    "removing one of your devices now takes your recovery key (where your identity is bound)"
                } else {
                    "your devices can remove each other again without the key"
                });
            }
            Command::RecoveryLink(nick) => {
                let net = self.need_net()?;
                let link = be.create_recovery_link(net, &nick).await?;
                let copied = copy_to_clipboard(&link);
                self.push_local(None, "==", &format!("recovery link for {nick}"), false);
                self.info("give it to them; on their new device they run:  /network recover <link> <nick> --key <their recovery key>");
                self.info("only their recovery key can use it. When they do, every device they had here is removed.");
                if copied {
                    self.info("the link is on your clipboard.");
                }
                self.info(&link);
            }
            Command::RecoveryForget => {
                be.forget_recovery_key().await;
                self.info("forgot the recovery key held in memory");
            }
            Command::RecoverySkip => {
                be.skip_recovery().await;
                self.info("won't suggest a recovery key again on this machine; /recovery setup makes one any time");
            }
            Command::DeviceName(name) => {
                be.set_device_name(&name).await?;
                self.info(&format!("this device is now called {} on your other devices", one_line(&name)));
            }
            Command::DeviceHistory(days) => {
                // How it goes is said in this buffer (the network's from the status buffer).
                let net = self.need_net()?;
                let here = self.current_id();
                let b = if here.network() == Some(net) { here } else { BufferId::Network(net) };
                be.request_history(&b, days as u64).await?;
            }
            Command::NetworkRevoke(id) => {
                let net = self.need_net()?;
                be.revoke_invite(net, &id).await?;
                self.info(&format!("invite {id} revoked; joins on it won't be admitted"));
            }
            Command::Nick(nick) => {
                let net = self.need_net()?;
                be.set_nick(net, &nick).await?;
                self.nets = be.networks().await;
            }
            Command::Avatar(path) => {
                // The terminal can't show it; everyone else's apps do.
                let image = match path {
                    Some(p) => {
                        let path = expand_home(&p);
                        Some(std::fs::read(&path).map_err(|e| ClientError::Invalid(format!("{}: {e}", path.display())))?)
                    }
                    None => None,
                };
                let set = image.is_some();
                be.set_avatar(image).await?;
                self.info(if set {
                    "avatar set on every network: others see it beside your nick in the apps"
                } else {
                    "avatar cleared on every network: others see the default one"
                });
            }
            Command::Join { channel, closed } => {
                let net = self.need_net()?;
                let b = if closed {
                    be.create_channel(net, &channel, true).await?
                } else {
                    match be.join_channel(net, &channel).await {
                        Ok(b) => b,
                        // `#chan~tag` names one of my closed channels: nothing to create.
                        Err(ClientError::NoSuchChannel(_)) if !channel.contains('~') => {
                            be.create_channel(net, &channel, false).await?
                        }
                        Err(e) => return Err(e),
                    }
                };
                self.go_to(b);
            }
            Command::Invite { nick, channel } => {
                let net = self.need_net()?;
                let b = self.chan_target(net, channel, "/invite <nick> #chan").await?;
                be.invite(&b, &nick).await?;
            }
            Command::Kick { nick, channel, reason } => {
                let net = self.need_net()?;
                let b = self.chan_target(net, channel, "/kick <nick> #chan [reason]").await?;
                be.kick(&b, &nick, reason.as_deref()).await?;
            }
            Command::Part(reason) => {
                let b = self.current_id();
                match b {
                    BufferId::Channel { .. } | BufferId::Query { .. } => {
                        be.part(&b, reason.as_deref()).await?
                    }
                    _ => return Err(ClientError::Invalid("/part works in channels and queries".into())),
                }
            }
            Command::Close => {
                if self.thread.is_some() || self.search.is_some() || self.show_nicks {
                    self.thread = None;
                    self.search = None;
                    self.show_nicks = false;
                    self.focus = Focus::Chat;
                } else {
                    let b = self.current_id();
                    match b {
                        BufferId::Channel { .. } | BufferId::Query { .. } => be.part(&b, None).await?,
                        _ => return Err(ClientError::Invalid("can't close this buffer".into())),
                    }
                }
            }
            Command::Topic(None) => {
                let t = self.current().info.topic.clone().filter(|t| !t.is_empty());
                match t {
                    Some(t) => self.info(&format!("topic: {t}")),
                    None => self.info("no topic set"),
                }
            }
            Command::Topic(Some(t)) => {
                let b = self.current_id();
                if !matches!(b, BufferId::Channel { .. }) {
                    return Err(ClientError::Invalid("/topic works in channels".into()));
                }
                be.set_topic(&b, &t).await?;
            }
            Command::Rename(new) => {
                let b = self.need_channel("/rename")?;
                be.rename_channel(&b, &new).await?;
            }
            Command::Mode(None) => {
                let b = self.need_channel("/mode")?;
                let info = &self.bufs[self.idx_of(&b).expect("current")].info;
                let mode = if info.closed {
                    "secret: not listed; members /invite others"
                } else if info.invite_only {
                    "invite-only: listed, but only members can add people (/invite)"
                } else {
                    "open: anyone on the network can /join"
                };
                let name = info.title.clone();
                self.info(&format!("{name} is {mode}"));
            }
            Command::Mode(Some(invite_only)) => {
                let b = self.need_channel("/mode")?;
                be.set_channel_invite_only(&b, invite_only).await?;
            }
            Command::Group(None) => {
                let b = self.need_channel("/group")?;
                let info = &self.bufs[self.idx_of(&b).expect("current")].info;
                let text = match &info.group {
                    Some(g) => format!("{} is filed under {g}", info.title),
                    None => format!("{} isn't in a group (/group <name> files it)", info.title),
                };
                self.info(&text);
            }
            Command::Group(Some(g)) => {
                let b = self.need_channel("/group")?;
                be.set_channel_group(&b, Some(&g)).await?;
            }
            Command::Ungroup => {
                let b = self.need_channel("/ungroup")?;
                be.set_channel_group(&b, None).await?;
            }
            Command::Move(up) => match self.current_id() {
                b @ BufferId::Channel { .. } => be.step_channel(&b, up).await?,
                BufferId::Network(n) => be.step_network(n, up).await?,
                _ => return Err(ClientError::Invalid("/move works in channels and network buffers".into())),
            },
            Command::Section(name) => {
                let b = self.need_channel("/section")?;
                be.move_channel(&b, name.as_deref().unwrap_or(""), None).await?;
                let title = self.bufs[self.idx_of(&b).expect("current")].info.title.clone();
                self.info(&match name {
                    Some(n) => format!("{title} is in your section {n} (only you see it)"),
                    None => format!("{title} is at the top, in no section"),
                });
            }
            Command::SectionMove(up) => {
                let b = self.need_channel("/section")?;
                let Some(name) = self.bufs[self.idx_of(&b).expect("current")].info.section.clone() else {
                    return Err(ClientError::Invalid("this channel is in no section; /section <name> files it".into()));
                };
                be.step_section(b.network().expect("channel"), &name, up).await?;
            }
            Command::SectionRename(to) => {
                let b = self.need_channel("/section")?;
                let Some(name) = self.bufs[self.idx_of(&b).expect("current")].info.section.clone() else {
                    return Err(ClientError::Invalid("this channel is in no section; /section <name> files it".into()));
                };
                be.rename_section(b.network().expect("channel"), &name, &to).await?;
            }
            Command::LayoutReset => {
                let net = self.need_net()?;
                be.reset_layout(net).await?;
                self.info("back to the shared groups in this network, on all your devices");
            }
            Command::List => {
                let net = self.need_net()?;
                let name = self.net_info(net).map(|n| n.name.clone()).unwrap_or_default();
                let mut chans = be.list_channels(net).await?;
                if chans.is_empty() {
                    self.info("no channels yet; /join #name creates one");
                } else {
                    chans.sort_by(|a, b| b.joined.cmp(&a.joined).then(a.display.cmp(&b.display)));
                    let w = chans.iter().map(|c| c.display.chars().count()).max().unwrap_or(8).max(7);
                    self.info(&format!("channels on {name} ({}):", chans.len()));
                    self.info(&format!("    {:<w$}  kind   users  topic", "channel"));
                    for c in chans {
                        let joined = if c.joined { "*" } else { " " };
                        let kind = if c.closed {
                            "secret"
                        } else if c.invite_only {
                            "invite"
                        } else {
                            "open"
                        };
                        let n = c.member_count.map(|n| n.to_string()).unwrap_or_else(|| "-".into());
                        let group = c.group.map(|g| format!("[{}] ", crate::format::clean(&g))).unwrap_or_default();
                        let topic = crate::format::truncate(&format!("{group}{}", crate::format::clean(&c.topic)), 40);
                        let shown = crate::format::clean(&c.display);
                        self.info(&format!("  {joined} {shown:<w$}  {kind:<6} {n:>5}  {topic}"));
                    }
                    self.info(
                        "* = joined · /join #name joins (or creates) an open channel · \
                         invite = listed, but members /invite others · \
                         /join #name secret creates a secret one: never listed to non-members, \
                         members /invite others; it shows as #name~tag, and any number may share \
                         a name",
                    );
                }
            }
            Command::Names => {
                let b = self.need_chat()?;
                let mut ms = be.names(&b).await?;
                ms.sort_by(|a, b| b.op.cmp(&a.op).then(a.nick.to_lowercase().cmp(&b.nick.to_lowercase())));
                let list: Vec<String> =
                    ms.iter().map(|m| format!("[{}{}]", if m.op { "@" } else { "" }, m.nick)).collect();
                self.info(&format!("{} members: {}", ms.len(), list.join(" ")));
                self.show_nicks = true;
                self.nick_dirty = true;
            }
            Command::Whois(nick) => {
                let net = self.need_net()?;
                let m = be.whois(net, &nick).await?;
                self.info(&format!(
                    "{}{}{}{}",
                    m.nick,
                    if m.op { " (op)" } else { "" },
                    if m.bot.is_some() { " (bot)" } else { "" },
                    if m.is_me { " (you)" } else { "" }
                ));
                self.info(&format!("  member      {}", m.id.to_hex()));
                self.info(&format!("  fingerprint {}", m.fingerprint.grouped()));
                if let Some(about) = &m.bot {
                    if !about.is_empty() {
                        self.info(&format!("  bot         {}", one_line(about)));
                    }
                    self.info("  whoever runs this bot can read every channel it is in");
                }
            }
            Command::Query(nick) => {
                let net = self.need_net()?;
                let b = be.open_query(net, &nick).await?;
                self.go_to(b);
            }
            Command::Msg { target, text } => {
                let net = self.need_net()?;
                let b = if target.starts_with('#') {
                    be.resolve_channel(net, &command::chan_name(&target)).await?
                } else {
                    be.open_query(net, &target).await?
                };
                be.send(&b, &text, None).await?;
            }
            Command::Reply { prefix, text } => {
                // From catch-up: the line's own buffer, wherever it is.
                let b = match self.catchup_buffer_of(&prefix) {
                    Some(b) => b,
                    None => self.need_chat()?,
                };
                let id = be.resolve_msgid(&b, &prefix).await?;
                be.send(&b, &text, Some(id)).await?;
            }
            Command::Thread(prefix) => {
                let b = self.need_chat()?;
                let root = be.resolve_msgid(&b, &prefix).await?;
                self.open_thread(b, root).await?;
            }
            Command::Edit { prefix, text } => {
                let b = self.need_chat()?;
                let id = be.resolve_msgid(&b, &prefix).await?;
                be.edit(&b, id, &text).await?;
            }
            Command::React { prefix, emoji } => {
                let b = self.need_chat()?;
                let id = be.resolve_msgid(&b, &prefix).await?;
                let me = self.my_nick(b.network()).unwrap_or_default().to_string();
                let already = self
                    .idx_of(&b)
                    .and_then(|i| self.bufs[i].lines.iter().find(|e| e.line.id == Some(id)))
                    .is_some_and(|e| e.line.reactions.iter().any(|r| r.emoji == emoji && r.nicks.contains(&me)));
                be.react(&b, id, &emoji, already).await?;
            }
            Command::Attach { path, caption } => {
                let b = self.need_chat()?;
                let path = expand_home(&path);
                let meta = std::fs::metadata(&path)
                    .map_err(|e| ClientError::Invalid(format!("{}: {e}", path.display())))?;
                if !meta.is_file() {
                    return Err(ClientError::Invalid(format!("{} is not a file", path.display())));
                }
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.info(&format!("sending {name} ({})…", rainshadow_core::files::human_size(meta.len())));
                let tx = self.jobs_tx.clone();
                tokio::spawn(async move {
                    let r = be.send_file(&b, &path, caption.as_deref().unwrap_or(""), None).await;
                    let _ = tx.send(r.map(|_| String::new()).map_err(|e| format!("{name} not sent: {e}")));
                });
            }
            Command::Save { prefix, path } => {
                let b = self.need_chat()?;
                let id = self.file_target(&b, prefix).await?;
                self.save_file(b, id, path.map(|p| expand_home(&p)), false);
            }
            Command::Open(prefix) => {
                let b = self.need_chat()?;
                let id = self.file_target(&b, prefix).await?;
                self.save_file(b, id, None, true);
            }
            Command::Search(q) => {
                let (scope, q) = match q.strip_prefix("-here") {
                    Some(rest) if rest.is_empty() || rest.starts_with(' ') => {
                        (Some(self.need_chat()?), rest.trim().to_string())
                    }
                    _ => (None, q),
                };
                if q.is_empty() {
                    return Err(ClientError::Invalid("/search <text>".into()));
                }
                let results = be.search(&q, scope.as_ref(), SEARCH_LIMIT).await?;
                if results.is_empty() {
                    self.info(&format!("no matches for {q:?}"));
                } else {
                    self.thread = None;
                    self.search = Some(SearchView { query: q, scope, results });
                }
            }
            Command::MarkUnread(prefix) => {
                let b = self.need_chat()?;
                let id = be.resolve_msgid(&b, &prefix).await?;
                be.mark_unread(&b, id).await?;
                self.unread_hold = Some(b);
                self.info(&format!("marked unread from {prefix}; it stays unread until you come back to it"));
            }
            Command::Op(nick) => {
                let net = self.need_net()?;
                be.set_op(net, &nick, true).await?;
            }
            Command::Deop(nick) => {
                let net = self.need_net()?;
                be.set_op(net, &nick, false).await?;
            }
            Command::Buffer(n) => {
                // Numbered from 0 (status), as in the buffer list.
                if n >= self.bufs.len() {
                    return Err(ClientError::Invalid(format!("no buffer {n}")));
                }
                self.switch_to(n);
            }
            Command::Poll => {
                let evs = be.poll_once().await?;
                self.info(&format!("polled: {} new events", evs.len()));
            }
            Command::Ids => self.show_ids = !self.show_ids,
            Command::Dev(Some(on)) => {
                self.cfg.dev = on;
                self.dev_dirty = true;
                if !on {
                    self.dev.clear();
                }
                let what = if on {
                    "dev mode on: group IDs and epochs in the title bar; /dev prints this network's IDs"
                } else {
                    "dev mode off"
                };
                match self.store.save(&self.cfg) {
                    Ok(()) => self.info(what),
                    Err(e) => self.error(&format!("{what}, but saving it failed: {e}")),
                }
            }
            Command::Dev(None) if !self.cfg.dev => {
                self.info("dev mode is off; /dev on shows protocol IDs, epochs and generations (display only)");
            }
            Command::Dev(None) => {
                // Status buffer: the first network, if there is one.
                let net = self.cur_net().or_else(|| self.nets.first().map(|n| n.id)).ok_or_else(|| {
                    ClientError::Invalid("no network yet; /dev shows a network's IDs".into())
                })?;
                self.dev_dump(net).await?;
            }
            Command::Help(None) => {
                for l in help::all() {
                    self.help_line(&l);
                }
            }
            Command::Help(Some(c)) if c == "start" => {
                let has_server = !be.servers().await.is_empty();
                for l in help::guide(has_server, false) {
                    self.info(&l);
                }
            }
            Command::Help(Some(c)) => {
                match help::one(&c) {
                    Some(lines) => {
                        for l in lines {
                            self.info(&l);
                        }
                    }
                    None => self.info(&command::usage(c.split(' ').next().unwrap_or(&c))),
                }
                // What it does, who sees it, what the server sees, undo (the shared catalog).
                if let Some(e) = rainshadow_commands::effects::effect(&c) {
                    for (label, text) in e.rows(&[]) {
                        self.info(&format!("  {label}: {text}"));
                    }
                }
            }
            Command::Quit => self.quit = true,
            Command::Next => {
                if !self.next_for_you() {
                    self.info("nothing is waiting for you");
                }
            }
            Command::Back => {
                if !self.go_back() {
                    self.info("nowhere to go back to");
                }
            }
            Command::CatchUp => self.open_catchup(),
            Command::Done(name) => {
                let net = match name {
                    Some(n) => Some(
                        self.nets
                            .iter()
                            .find(|x| x.name.eq_ignore_ascii_case(&n))
                            .map(|x| x.id)
                            .ok_or_else(|| ClientError::Invalid(format!("no network called {n}; /done [network]")))?,
                    ),
                    // In the catch-up view or the status buffer: everywhere.
                    None if self.catchup.is_some() => None,
                    None => self.current_id().network(),
                };
                let n = self.done(net).await;
                let where_ = net.and_then(|n| self.net_info(n)).map(|n| format!(" on {}", one_line(&n.name))).unwrap_or_default();
                let what = if n == 1 { "1 buffer".to_string() } else { format!("{n} buffers") };
                self.info(&format!("marked {what} read{where_}, on this machine only; nobody is told"));
            }
            Command::Follow(prefix) => self.follow(prefix, true).await?,
            Command::Unfollow(prefix) => self.follow(prefix, false).await?,
            Command::Notify(None) => {
                let b = self.need_chat()?;
                let level = self.idx_of(&b).map(|i| self.bufs[i].info.notify).unwrap_or_default();
                let title = self.title_of(&b);
                self.info(&format!("{title} notifies {}; /notify all|you|quiet changes it (on this machine)", notify_words(level)));
            }
            Command::Notify(Some(choice)) => {
                let b = self.need_chat()?;
                let level = match choice {
                    command::NotifyChoice::All => NotifyLevel::All,
                    command::NotifyChoice::You => NotifyLevel::ForYou,
                    command::NotifyChoice::Quiet => NotifyLevel::Quiet,
                };
                be.set_notify(&b, level).await?;
                if let Some(i) = self.idx_of(&b) {
                    self.bufs[i].info.notify = level;
                }
                let title = self.title_of(&b);
                self.info(&format!("{title} now notifies {} (on this machine only)", notify_words(level)));
            }
            Command::NotifyBlock { nick, block: blocked } => {
                let b = self.need_chat()?;
                be.set_wake_blocked(&b, &nick, blocked).await?;
                let title = self.title_of(&b);
                let nick = one_line(&nick);
                self.info(&if blocked {
                    format!("{nick} can no longer wake this device through {title}; they aren't told (/notify unblock {nick} undoes it)")
                } else {
                    format!("{nick} can wake this device through {title} again")
                });
            }
            Command::HookAdd(name) => {
                let b = self.need_channel("/hook add")?;
                let link = be.hook_add(&b, &name).await?;
                let copied = copy_to_clipboard(&link);
                self.push_local(None, "==", &format!("webhook {name}"), false);
                self.info("give this link to whatever will post here: `rainshadow-hook send --link <link> --text ...` in a script or a GitHub Action step, or `rainshadow-hook serve` in front of a provider that only POSTs plain webhooks:");
                self.info(&link);
                if copied {
                    self.info("the link is on your clipboard (don't select it above; just paste it).");
                }
                self.info("whoever holds the link can post into this channel; the server can't read what they post. /hook remove revokes it.");
            }
            Command::HookList => {
                let b = self.need_channel("/hook")?;
                let hooks = be.hooks(&b).await?;
                if hooks.is_empty() {
                    self.info("no webhooks here; /hook add <name> makes one");
                }
                for h in hooks {
                    let by = if h.mine { "you".to_string() } else { h.created_by.clone() };
                    self.info(&format!(
                        "{}  (added by {by}; key rotated {} time{})  /hook link {} shows its link",
                        h.name,
                        h.rotations,
                        if h.rotations == 1 { "" } else { "s" },
                        h.name
                    ));
                }
            }
            Command::HookLink(name) => {
                let b = self.need_channel("/hook link")?;
                let link = be.hook_link(&b, &name).await?;
                let copied = copy_to_clipboard(&link);
                self.info(&link);
                if copied {
                    self.info("the link is on your clipboard.");
                }
            }
            Command::HookRemove(name) => {
                let b = self.need_channel("/hook remove")?;
                be.hook_remove(&b, &name).await?;
                self.info(&format!("webhook {name} removed; its link no longer works"));
            }
            Command::HighlightAdd(w) | Command::HighlightDel(w) if w.is_empty() => {
                return Err(ClientError::Invalid("/highlight add|del <word>".into()));
            }
            Command::HighlightAdd(w) => self.highlight(Some((w, true))).await?,
            Command::HighlightDel(w) => self.highlight(Some((w, false))).await?,
            Command::HighlightList => self.highlight(None).await?,
            Command::Verify(nick) => {
                let net = self.need_net()?;
                let m = be.mark_compared(net, &nick).await?;
                self.nick_dirty = true;
                self.info(&format!(
                    "marked {} as compared: {} (on this machine only; it resets loudly if their key changes)",
                    one_line(&m.nick),
                    crate::trust::fp_groups(&m.fingerprint.to_hex())
                ));
            }
            Command::Unverify(nick) => {
                let net = self.need_net()?;
                be.unmark_compared(net, &nick).await?;
                self.nick_dirty = true;
                self.info(&format!("forgot that you compared {}", one_line(&nick)));
            }
            Command::Why(prefix) => self.why(&prefix).await?,
            Command::Privacy(topic) => self.privacy(topic).await,
            Command::NetworkInviteNote(note) => self.network_invite(Some(note)).await?,
        }
        Ok(())
    }

    /// Group titles get their own marker; entries are indented.
    fn help_line(&mut self, l: &str) {
        if l.starts_with(' ') {
            self.info(l);
        } else {
            self.push_local(None, "==", l, false);
        }
    }

    /// Switch to `b` now if we have it, else as soon as its BufferOpened arrives.
    fn go_to(&mut self, b: BufferId) {
        match self.idx_of(&b) {
            Some(i) => self.switch_to(i),
            None => self.pending_switch = Some(b),
        }
    }

    /// Apply every queued backend event without blocking (tests, and the main loop's drain).
    pub fn drain(&mut self, rx: &mut tokio::sync::broadcast::Receiver<Event>) -> bool {
        use tokio::sync::broadcast::error::TryRecvError;
        loop {
            match rx.try_recv() {
                Ok(ev) => self.on_event(ev),
                Err(TryRecvError::Lagged(_)) => return true,
                Err(_) => return false,
            }
        }
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::{Clip, unix_clipboard_tools};

    fn names(tools: &[super::ClipTool]) -> Vec<&'static str> {
        tools.iter().map(|(prog, _)| *prog).collect()
    }

    #[test]
    fn wayland_first_then_x11() {
        assert_eq!(
            names(&unix_clipboard_tools(Clip::Copy, true)),
            ["wl-copy", "xclip", "xsel"]
        );
        assert_eq!(
            names(&unix_clipboard_tools(Clip::Paste, true)),
            ["wl-paste", "xclip", "xsel"]
        );
    }

    #[test]
    fn x11_only_without_wayland() {
        assert_eq!(
            names(&unix_clipboard_tools(Clip::Copy, false)),
            ["xclip", "xsel"]
        );
        assert_eq!(
            names(&unix_clipboard_tools(Clip::Paste, false)),
            ["xclip", "xsel"]
        );
    }

    #[test]
    fn paste_reads_the_clipboard_selection() {
        for (prog, args) in unix_clipboard_tools(Clip::Paste, true) {
            match prog {
                "wl-paste" => assert_eq!(args, ["--no-newline"]),
                "xclip" => assert_eq!(args, ["-selection", "clipboard", "-o"]),
                "xsel" => assert_eq!(args, ["--clipboard", "--output"]),
                other => panic!("unexpected tool {other}"),
            }
        }
        for (prog, args) in unix_clipboard_tools(Clip::Copy, true) {
            assert!(
                !args.contains(&"-o") && !args.contains(&"--output"),
                "{prog} {args:?} would read, not write"
            );
        }
    }
}
