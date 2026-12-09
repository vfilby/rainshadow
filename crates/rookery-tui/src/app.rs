//! UI state and command execution. Rendering lives in `ui`; key handling and event folding
//! are synchronous, anything that talks to the backend is `async` and awaited by the loop.

use std::collections::HashSet;
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rookery_core::{
    BufferId, BufferInfo, ChatLine, ClientError, Event, LineKind, Member, MsgId, NetworkId,
    NetworkInfo,
};

use crate::backend::Backend;
use crate::banner;
use crate::command::{self, Command};
use crate::format::is_highlight;

/// History lines loaded per buffer.
pub const HISTORY: usize = 500;

#[derive(Clone, Debug)]
pub struct Entry {
    pub line: ChatLine,
    /// Local error (red).
    pub error: bool,
    /// Raw text (banner): rendered verbatim, no time/nick columns.
    pub raw: bool,
}

#[derive(Debug)]
pub struct BufView {
    pub info: BufferInfo,
    pub lines: Vec<Entry>,
    pub unread: usize,
    pub highlight: bool,
    /// Rendered rows scrolled up from the bottom.
    pub scroll: usize,
}

#[derive(Debug)]
pub struct ThreadView {
    pub buffer: BufferId,
    pub root: MsgId,
    pub ids: HashSet<MsgId>,
    pub lines: Vec<ChatLine>,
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
    pub nicklist: Vec<Member>,
    pub nets: Vec<NetworkInfo>,
    pub tz_offset_secs: i32,
    pub quit: bool,
    /// Last rendered chat height (for paging).
    pub chat_height: usize,
    default_nick: String,
    pending_switch: Option<BufferId>,
    nick_dirty: bool,
    nets_dirty: bool,
    need_history: Vec<BufferId>,
    /// The current buffer was viewed (switched to, or got lines while shown): tell the backend.
    read_dirty: bool,
    /// `/network join` is pending: switch to the network once it completes.
    awaiting_join: bool,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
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
    }
}

/// Best effort: put `text` on the clipboard. Never under `cargo test`.
///
/// Sends OSC 52 so the terminal you're typing in sets *its* clipboard; that works over
/// SSH and through tmux (`set-clipboard on`), where `pbcopy` would only fill the remote
/// Mac's clipboard. Also runs `pbcopy` for the local case and for terminals without OSC 52.
fn copy_to_clipboard(text: &str) -> bool {
    if cfg!(test) {
        return false;
    }
    let osc52 = crossterm::execute!(
        std::io::stdout(),
        crossterm::clipboard::CopyToClipboard::to_clipboard_from(text)
    )
    .is_ok();
    osc52 | pbcopy(text)
}

fn pbcopy(text: &str) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    use std::io::Write;
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() else {
        return false;
    };
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut s| s.write_all(text.as_bytes()).is_ok());
    child.wait().is_ok_and(|st| st.success()) && wrote
}

/// Best effort: read the macOS clipboard via `pbpaste`. Never under `cargo test`.
fn read_clipboard() -> Option<String> {
    if cfg!(test) || !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("pbpaste").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn err_text(e: &ClientError) -> String {
    e.to_string()
}

impl App {
    /// Build the UI state from the backend's current local state.
    pub async fn new(backend: Arc<dyn Backend>, tz_offset_secs: i32) -> App {
        let default_nick = std::env::var("USER").unwrap_or_else(|_| "raven".into());
        let mut app = App {
            backend,
            bufs: vec![],
            cur: 0,
            input: String::new(),
            cursor: 0,
            history: vec![],
            hist_pos: None,
            hist_stash: String::new(),
            show_ids: true,
            thread: None,
            nicklist: vec![],
            nets: vec![],
            tz_offset_secs,
            quit: false,
            chat_height: 20,
            default_nick,
            pending_switch: None,
            nick_dirty: true,
            nets_dirty: false,
            need_history: vec![],
            read_dirty: true,
            awaiting_join: false,
        };
        app.reload().await;
        app
    }

    /// Re-read everything from the backend (startup, or after the event stream lagged).
    pub async fn reload(&mut self) {
        let cur_id = self.bufs.get(self.cur).map(|b| b.info.id.clone());
        self.nets = self.backend.networks().await;
        let infos = self.backend.buffers().await;
        let mut bufs = Vec::new();
        if !infos.iter().any(|b| b.id == BufferId::Status) {
            bufs.push(self.empty_view(BufferInfo {
                id: BufferId::Status,
                title: "status".into(),
                topic: None,
                unread: 0,
                invite_only: false,
            }));
        }
        for info in infos {
            let lines = self.backend.history(&info.id, HISTORY).await.unwrap_or_default();
            let unread = info.unread;
            let mut v = self.empty_view(info);
            v.unread = unread;
            v.lines = lines.into_iter().map(|line| Entry { line, error: false, raw: false }).collect();
            bufs.push(v);
        }
        // Keep the banner and local lines of the status buffer across reloads.
        if let Some(old) = self.bufs.iter_mut().find(|b| b.info.id == BufferId::Status) {
            if let Some(new) = bufs.iter_mut().find(|b| b.info.id == BufferId::Status) {
                let mut kept = std::mem::take(&mut old.lines);
                kept.extend(std::mem::take(&mut new.lines));
                new.lines = kept;
            }
        } else if let Some(st) = bufs.iter_mut().find(|b| b.info.id == BufferId::Status) {
            let mut lines: Vec<Entry> = banner::banner_lines()
                .into_iter()
                .map(|t| Entry { line: local_line(BufferId::Status, "", &t), error: false, raw: true })
                .collect();
            lines.append(&mut st.lines);
            st.lines = lines;
        }
        self.bufs = bufs;
        self.sort_bufs();
        self.cur = cur_id
            .and_then(|id| self.bufs.iter().position(|b| b.info.id == id))
            .unwrap_or(0);
        self.bufs[self.cur].unread = 0;
        self.nick_dirty = true;
        self.read_dirty = true;
    }

    fn empty_view(&self, info: BufferInfo) -> BufView {
        BufView { info, lines: vec![], unread: 0, highlight: false, scroll: 0 }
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

    fn net_pos(&self, n: NetworkId) -> usize {
        self.nets.iter().position(|x| x.id == n).unwrap_or(usize::MAX / 2)
    }

    fn sort_bufs(&mut self) {
        let cur_id = self.bufs.get(self.cur).map(|b| b.info.id.clone());
        let key = |app: &App, b: &BufView| -> (u8, usize, u8, String) {
            match &b.info.id {
                BufferId::Status => (0, 0, 0, String::new()),
                BufferId::Network(n) => (1, app.net_pos(*n), 0, String::new()),
                BufferId::Channel { network, name } => (1, app.net_pos(*network), 1, name.clone()),
                BufferId::Query { network, .. } => {
                    (1, app.net_pos(*network), 2, b.info.title.to_lowercase())
                }
            }
        };
        let mut bufs = std::mem::take(&mut self.bufs);
        bufs.sort_by_cached_key(|b| key(self, b));
        self.bufs = bufs;
        if let Some(id) = cur_id
            && let Some(i) = self.bufs.iter().position(|b| b.info.id == id) {
                self.cur = i;
            }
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
            BufferId::Channel { name, .. } => name.clone(),
            BufferId::Query { peer, .. } => peer.to_hex()[..8].to_string(),
        };
        let v = self.empty_view(BufferInfo { id: id.clone(), title, topic: None, unread: 0, invite_only: false });
        self.bufs.push(v);
        self.sort_bufs();
        self.need_history.push(id.clone());
        self.idx_of(id).expect("just added")
    }

    pub fn switch_to(&mut self, idx: usize) {
        if idx < self.bufs.len() {
            self.cur = idx;
            let b = &mut self.bufs[idx];
            b.unread = 0;
            b.highlight = false;
            b.scroll = 0;
            self.thread = None;
            self.nick_dirty = true;
            self.read_dirty = true;
        }
    }

    fn push_local(&mut self, buffer: Option<BufferId>, marker: &str, text: &str, error: bool) {
        let id = buffer.unwrap_or_else(|| self.current_id());
        let i = self.view_for(&id);
        for t in text.lines() {
            self.bufs[i].lines.push(Entry { line: local_line(id.clone(), marker, t), error, raw: false });
        }
        if i != self.cur && error {
            self.bufs[i].highlight = true;
        }
    }

    /// Informational line in the current buffer.
    pub fn info(&mut self, text: &str) {
        self.push_local(None, "--", text, false);
    }

    pub fn error(&mut self, text: &str) {
        self.push_local(None, "!!", text, true);
    }

    // ------------------------------------------------------------------ events

    pub fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Line(l) => self.add_line(l),
            Event::LineUpdated(l) => {
                if let Some(i) = self.idx_of(&l.buffer)
                    && let Some(e) = self.bufs[i].lines.iter_mut().find(|e| e.line.id.is_some() && e.line.id == l.id) {
                        e.line = l.clone();
                    }
                if let Some(t) = self.thread.as_mut()
                    && let Some(x) = t.lines.iter_mut().find(|x| x.id == l.id) {
                        *x = l;
                    }
            }
            Event::BufferOpened(info) => {
                let id = info.id.clone();
                match self.idx_of(&id) {
                    Some(i) => self.bufs[i].info = info,
                    None => {
                        self.bufs.push(self.empty_view(info));
                        self.need_history.push(id.clone());
                        self.sort_bufs();
                    }
                }
                if let BufferId::Network(_) = id {
                    self.nets_dirty = true;
                }
                if self.pending_switch.as_ref() == Some(&id) {
                    self.pending_switch = None;
                    if let Some(i) = self.idx_of(&id) {
                        self.switch_to(i);
                    }
                }
            }
            Event::BufferClosed(id) => {
                if let Some(i) = self.idx_of(&id) {
                    let cur_id = self.current_id();
                    self.bufs.remove(i);
                    if self.thread.as_ref().is_some_and(|t| t.buffer == id) {
                        self.thread = None;
                    }
                    self.cur = if cur_id == id {
                        i.saturating_sub(1).min(self.bufs.len().saturating_sub(1))
                    } else {
                        self.idx_of(&cur_id).unwrap_or(0)
                    };
                    self.nick_dirty = true;
                }
            }
            Event::Topic { buffer, topic, .. } => {
                let i = self.view_for(&buffer);
                self.bufs[i].info.topic = Some(topic);
            }
            Event::MembersChanged(_) => {
                self.nick_dirty = true;
                self.nets_dirty = true;
            }
            Event::NetworkJoined(info) => {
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
        }
    }

    fn add_line(&mut self, l: ChatLine) {
        let i = self.view_for(&l.buffer);
        if l.id.is_some() && self.bufs[i].lines.iter().any(|e| e.line.id == l.id) {
            return;
        }
        if let Some(t) = self.thread.as_mut()
            && t.buffer == l.buffer && l.reply_to.is_some_and(|p| t.ids.contains(&p)) {
                if let Some(id) = l.id {
                    t.ids.insert(id);
                }
                t.lines.push(l.clone());
            }
        let hl = !l.mine
            && l.kind != LineKind::Notice
            && (matches!(l.buffer, BufferId::Query { .. })
                || self.my_nick(l.buffer.network()).is_some_and(|n| is_highlight(&l.text, n)));
        let b = &mut self.bufs[i];
        if i != self.cur {
            if l.kind != LineKind::Notice {
                b.unread += 1;
            }
            b.highlight |= hl;
        } else {
            self.read_dirty = true;
            if b.scroll > 0 {
                b.scroll += 1;
            }
        }
        b.lines.push(Entry { line: l, error: false, raw: false });
    }

    /// Follow-up work requested by events (network reads). Call once per loop turn.
    pub async fn sync(&mut self) {
        if self.nets_dirty {
            self.nets_dirty = false;
            self.nets = self.backend.networks().await;
            for b in self.bufs.iter_mut() {
                if let BufferId::Network(n) = b.info.id
                    && let Some(ni) = self.nets.iter().find(|x| x.id == n) {
                        b.info.title = ni.name.clone();
                    }
            }
            self.sort_bufs();
        }
        for id in std::mem::take(&mut self.need_history) {
            if let Ok(hist) = self.backend.history(&id, HISTORY).await
                && let Some(i) = self.idx_of(&id) {
                    // Backend history is authoritative; keep only our local error lines.
                    let local: Vec<Entry> = self.bufs[i].lines.drain(..).filter(|e| e.error).collect();
                    self.bufs[i].lines = hist.into_iter().map(|line| Entry { line, error: false, raw: false }).collect();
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
        if self.read_dirty && !self.bufs.is_empty() {
            self.read_dirty = false;
            self.backend.mark_read(&self.current_id()).await;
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
    }

    // ------------------------------------------------------------------ keys

    /// Bracketed paste: insert at the cursor as one piece. Newlines become spaces so a
    /// multi-line paste (e.g. a wrapped invite link) doesn't submit half a command.
    pub fn on_paste(&mut self, text: &str) {
        let text: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        let at = self.byte_at(self.cursor);
        self.input.insert_str(at, &text);
        self.cursor += text.chars().count();
        self.hist_pos = None;
    }

    /// Handle a key. Returns a submitted input line (Enter) for [`App::submit`].
    pub fn on_key(&mut self, k: KeyEvent) -> Option<String> {
        if k.kind == KeyEventKind::Release {
            return None;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        match k.code {
            KeyCode::Char('c') | KeyCode::Char('d') if ctrl => self.quit = true,
            KeyCode::Char('n') if ctrl => self.switch_to((self.cur + 1) % self.bufs.len()),
            KeyCode::Char('p') if ctrl => {
                self.switch_to((self.cur + self.bufs.len() - 1) % self.bufs.len())
            }
            KeyCode::Right if alt => self.switch_to((self.cur + 1) % self.bufs.len()),
            KeyCode::Left if alt => self.switch_to((self.cur + self.bufs.len() - 1) % self.bufs.len()),
            KeyCode::Char(c) if alt && c.is_ascii_digit() => {
                let n = c.to_digit(10).unwrap() as usize;
                self.switch_to(if n == 0 { 9 } else { n - 1 });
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
            KeyCode::PageUp => {
                let page = self.chat_height.saturating_sub(2).max(1);
                self.bufs[self.cur].scroll += page;
            }
            KeyCode::PageDown => {
                let page = self.chat_height.saturating_sub(2).max(1);
                let b = &mut self.bufs[self.cur];
                b.scroll = b.scroll.saturating_sub(page);
            }
            KeyCode::F(2) => self.show_ids = !self.show_ids,
            KeyCode::Esc => self.thread = None,
            KeyCode::Tab => self.complete_nick(),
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

    fn complete_nick(&mut self) {
        let at = self.byte_at(self.cursor);
        let before = &self.input[..at];
        let start = before.rfind(' ').map(|i| i + 1).unwrap_or(0);
        let prefix = before[start..].to_lowercase();
        if prefix.is_empty() {
            return;
        }
        if let Some(m) = self.nicklist.iter().find(|m| !m.is_me && m.nick.to_lowercase().starts_with(&prefix)) {
            let suffix = if start == 0 { ": " } else { " " };
            let repl = format!("{}{suffix}", m.nick);
            self.input.replace_range(start..at, &repl);
            self.cursor = self.input[..start + repl.len()].chars().count();
        }
    }

    // ------------------------------------------------------------------ commands

    /// Execute an input line. Errors are shown in the current buffer.
    pub async fn submit(&mut self, input: &str) {
        match command::parse(input) {
            Ok(cmd) => {
                if let Err(e) = self.exec(cmd).await {
                    self.error(&err_text(&e));
                }
            }
            Err(msg) if msg.is_empty() => {}
            Err(msg) => self.error(&msg),
        }
    }

    fn need_net(&self) -> Result<NetworkId, ClientError> {
        self.cur_net().ok_or_else(|| {
            ClientError::Invalid("no network; /network create <name> or /network join <link> <nick>".into())
        })
    }

    /// The buffer that message-addressing commands apply to (thread view → its channel).
    fn target_buffer(&self) -> BufferId {
        self.thread.as_ref().map(|t| t.buffer.clone()).unwrap_or_else(|| self.current_id())
    }

    fn need_chat(&self) -> Result<BufferId, ClientError> {
        match self.target_buffer() {
            BufferId::Status => Err(ClientError::Invalid(
                "this is the status buffer; switch to a network, channel or query (Ctrl-N)".into(),
            )),
            b => Ok(b),
        }
    }

    async fn exec(&mut self, cmd: Command) -> Result<(), ClientError> {
        let be = self.backend.clone();
        match cmd {
            Command::Say(text) => {
                if self.target_buffer() == BufferId::Status && text.contains("rookery://") {
                    return Err(ClientError::Invalid(
                        "that looks like an invite link; join with:  /network join <link> <nick>".into(),
                    ));
                }
                let b = self.need_chat()?;
                let reply_to = self.thread.as_ref().map(|t| t.root);
                be.send(&b, &text, reply_to).await?;
            }
            Command::Me(text) => {
                let b = self.need_chat()?;
                let reply_to = self.thread.as_ref().map(|t| t.root);
                be.send_action(&b, &text, reply_to).await?;
            }
            Command::ServerAdd { url, token } => {
                let s = be.add_server(&url, &token).await?;
                self.info(&format!("server {} added (messages kept {} days)", s.url, s.ttl_secs / 86400));
            }
            Command::ServerList => {
                let servers = be.servers().await;
                if servers.is_empty() {
                    self.info("no servers; /server add <url> <token>");
                }
                for s in servers {
                    self.info(&format!("server {}  ttl {}d", s.url, s.ttl_secs / 86400));
                }
            }
            Command::NetworkCreate { name, nick } => {
                let nick = nick.unwrap_or_else(|| self.default_nick.clone());
                let id = be.create_network(None, &name, &nick).await?;
                self.nets = be.networks().await;
                self.pending_switch = Some(BufferId::Network(id));
                if let Some(i) = self.idx_of(&BufferId::Network(id)) {
                    self.pending_switch = None;
                    self.switch_to(i);
                }
                self.info(&format!("network {name} created; /network invite to bring in the flock"));
            }
            Command::NetworkInvite => {
                let net = self.need_net()?;
                let link = be.create_invite(net).await?;
                // The link wraps in the chat pane, so selecting it in the terminal picks up
                // pane borders. The clipboard is the primary path; the printed copy is a fallback.
                if copy_to_clipboard(&link) {
                    self.info("invite link copied to your clipboard (don't select it below; just paste it).");
                    self.info("  over SSH this needs a terminal with OSC 52 (iTerm2, Ghostty, WezTerm, kitty; not Terminal.app)");
                    self.info("send it to them privately; they run:  /network join <paste> <nick>");
                    self.info("  (on this Mac, /network join <nick> reads the link from the clipboard)");
                } else {
                    self.info("send this invite link to them privately; they run:  /network join <link> <nick>");
                }
                self.info("single-use; keep this client running until they're admitted.");
                self.info(&link);
            }
            Command::NetworkJoin { link, nick } => {
                let link = match link {
                    Some(l) => l,
                    None => match read_clipboard().filter(|c| c.contains("rookery://")) {
                        Some(c) => command::clean_link(&c),
                        None => {
                            return Err(ClientError::Invalid(
                                "no rookery:// link on the clipboard; use /network join <link> <nick>".into(),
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
                self.info("join request left in the drop; waiting for an op's client to admit you…");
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
            Command::Nick(nick) => {
                let net = self.need_net()?;
                be.set_nick(net, &nick).await?;
                self.nets = be.networks().await;
            }
            Command::Join { channel, invite_only } => {
                let net = self.need_net()?;
                let b = if invite_only {
                    be.create_channel(net, &channel, true).await?
                } else {
                    match be.join_channel(net, &channel).await {
                        Ok(b) => b,
                        Err(ClientError::NoSuchChannel(_)) => be.create_channel(net, &channel, false).await?,
                        Err(e) => return Err(e),
                    }
                };
                self.go_to(b);
            }
            Command::Invite { nick, channel } => {
                let net = self.need_net()?;
                let b = match channel {
                    Some(name) => BufferId::Channel { network: net, name },
                    None => match self.target_buffer() {
                        b @ BufferId::Channel { .. } => b,
                        _ => return Err(ClientError::Invalid("/invite <nick> #chan (or run it in the channel)".into())),
                    },
                };
                be.invite(&b, &nick).await?;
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
                if self.thread.is_some() {
                    self.thread = None;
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
            Command::List => {
                let net = self.need_net()?;
                let chans = be.list_channels(net).await?;
                if chans.is_empty() {
                    self.info("no channels yet; /join #name creates one");
                }
                for c in chans {
                    let joined = if c.joined { "*" } else { " " };
                    let mode = if c.invite_only { "+i" } else { "  " };
                    let n = c.member_count.map(|n| format!("{n:>3}")).unwrap_or_else(|| "  -".into());
                    self.info(&format!("{joined} {:<16} {mode} {n}  {}", c.name, c.topic));
                }
            }
            Command::Names => {
                let b = self.need_chat()?;
                let mut ms = be.names(&b).await?;
                ms.sort_by(|a, b| b.op.cmp(&a.op).then(a.nick.to_lowercase().cmp(&b.nick.to_lowercase())));
                let list: Vec<String> =
                    ms.iter().map(|m| format!("[{}{}]", if m.op { "@" } else { "" }, m.nick)).collect();
                self.info(&format!("{} members: {}", ms.len(), list.join(" ")));
            }
            Command::Whois(nick) => {
                let net = self.need_net()?;
                let m = be.whois(net, &nick).await?;
                self.info(&format!("{}{}{}", m.nick, if m.op { " (op)" } else { "" }, if m.is_me { " (you)" } else { "" }));
                self.info(&format!("  member      {}", m.id.to_hex()));
                self.info(&format!("  fingerprint {}", m.fingerprint.grouped()));
            }
            Command::Query(nick) => {
                let net = self.need_net()?;
                let b = be.open_query(net, &nick).await?;
                self.go_to(b);
            }
            Command::Msg { target, text } => {
                let net = self.need_net()?;
                let b = if target.starts_with('#') {
                    BufferId::Channel { network: net, name: command::chan_name(&target) }
                } else {
                    be.open_query(net, &target).await?
                };
                be.send(&b, &text, None).await?;
            }
            Command::Reply { prefix, text } => {
                let b = self.need_chat()?;
                let id = be.resolve_msgid(&b, &prefix).await?;
                be.send(&b, &text, Some(id)).await?;
            }
            Command::Thread(prefix) => {
                let b = self.need_chat()?;
                let root = be.resolve_msgid(&b, &prefix).await?;
                let lines = be.thread(&b, root).await?;
                let ids = lines.iter().filter_map(|l| l.id).collect();
                self.thread = Some(ThreadView { buffer: b, root, ids, lines });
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
            Command::Op(nick) => {
                let net = self.need_net()?;
                be.set_op(net, &nick, true).await?;
            }
            Command::Deop(nick) => {
                let net = self.need_net()?;
                be.set_op(net, &nick, false).await?;
            }
            Command::Buffer(n) => {
                if n > self.bufs.len() {
                    return Err(ClientError::Invalid(format!("no buffer {n}")));
                }
                self.switch_to(n - 1);
            }
            Command::Poll => {
                let evs = be.poll_once().await?;
                self.info(&format!("polled: {} new events", evs.len()));
            }
            Command::Ids => self.show_ids = !self.show_ids,
            Command::Help(None) => {
                self.info("commands:");
                for (_, u) in command::HELP {
                    self.info(&format!("  {u}"));
                }
                self.info("keys: Alt-1..9 / Ctrl-N/P buffers · PgUp/PgDn scroll · Tab nick · F2 ids · Esc close thread");
            }
            Command::Help(Some(c)) => self.info(&command::usage(&c)),
            Command::Quit => self.quit = true,
        }
        Ok(())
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
