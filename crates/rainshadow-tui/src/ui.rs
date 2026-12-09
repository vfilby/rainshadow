//! Weechat-style layout:
//!
//! ```text
//! ┌ title / topic ─────────────────────────────────────────────┐
//! │ buffers  │ chat                                   │ nicks   │
//! ├ status bar ────────────────────────────────────────────────┤
//! │ [nick] input                                               │
//! ```

use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use rainshadow_core::{BufferId, ChatLine, MsgId};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Entry, HitMap, RowHit};
use crate::format::{self, LineCtx, nick_color};

pub const BUFLIST_W: u16 = 22;
pub const NICKLIST_W: u16 = 18;

const BAR_BG: Color = Color::Indexed(236);
const TITLE_BG: Color = Color::Indexed(24);
const FLASH_BG: Color = Color::Indexed(125);
const RAVEN: Color = Color::Indexed(105);
const MENTION: Color = Color::LightMagenta;

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let show_nicks = !app.nicklist.is_empty() && area.width > BUFLIST_W + NICKLIST_W + 30;
    let mut cols = vec![Constraint::Length(BUFLIST_W), Constraint::Min(20)];
    if show_nicks {
        cols.push(Constraint::Length(NICKLIST_W));
    }
    let main = Layout::default().direction(Direction::Horizontal).constraints(cols).split(rows[1]);

    let mut hit = HitMap { buflist: main[0], chat: main[1], nicklist: show_nicks.then(|| main[2]), ..Default::default() };
    draw_title(f, app, rows[0]);
    draw_buflist(f, app, main[0]);
    draw_chat(f, app, main[1], &mut hit);
    if show_nicks {
        draw_nicklist(f, app, main[2]);
    }
    draw_status(f, app, rows[2]);
    draw_input(f, app, rows[3]);
    app.hit = hit;
}

fn draw_title(f: &mut Frame, app: &App, area: Rect) {
    if let Some(flash) = app.flash_text() {
        let text = format!(" ◆ mention · {flash}");
        let p = Paragraph::new(format::truncate(&format::clean(&text), area.width as usize))
            .style(Style::default().bg(FLASH_BG).fg(Color::White).add_modifier(Modifier::BOLD));
        f.render_widget(p, area);
        return;
    }
    let b = app.current();
    let text = if let Some(s) = &app.search {
        let scope = s.scope.as_ref().map(|b| app.title_of(b)).unwrap_or_else(|| "all buffers".into());
        let n = s.results.len();
        let m = if n == 1 { "match" } else { "matches" };
        format!(" search {:?} in {scope} · {n} {m}, newest first · click one to go there · Esc to close", s.query)
    } else if let Some(t) = &app.thread {
        let root_nick = t.lines.first().map(|l| l.nick.as_str()).unwrap_or("?");
        format!(
            " thread in {} · started by {} · {} replies · Esc to close",
            b.info.title,
            root_nick,
            t.lines.len().saturating_sub(1)
        )
    } else {
        match (&b.info.id, &b.info.topic) {
            (BufferId::Status, _) => format!(" rainshadow v{} · status", env!("CARGO_PKG_VERSION")),
            (_, Some(t)) if !t.is_empty() => format!(" {}: {}", b.info.title, t),
            (BufferId::Query { .. }, _) => format!(" query with {} · end-to-end encrypted (MLS, X-Wing)", b.info.title),
            _ => format!(" {}", b.info.title),
        }
    };
    let p = Paragraph::new(format::truncate(&format::clean(&text), area.width as usize))
        .style(Style::default().bg(TITLE_BG).fg(Color::White));
    f.render_widget(p, area);
}

fn draw_buflist(f: &mut Frame, app: &App, area: Rect) {
    let inner_w = area.width.saturating_sub(1) as usize;
    let mut lines = Vec::new();
    for (i, b) in app.bufs.iter().enumerate() {
        let indent = match b.info.id {
            BufferId::Status | BufferId::Network(_) => "",
            _ => "  ",
        };
        let mut name = format::clean(&b.info.title);
        if b.info.invite_only {
            name.push_str(" +i");
        }
        let num = format!("{:>2}.", i + 1);
        let mut name_style = match b.info.id {
            BufferId::Network(_) => Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            BufferId::Status => Style::default().fg(RAVEN),
            BufferId::Query { .. } => Style::default().fg(Color::LightCyan),
            BufferId::Channel { .. } => Style::default().fg(Color::Gray),
        };
        if b.highlight {
            name_style = Style::default().fg(MENTION).add_modifier(Modifier::BOLD);
        } else if b.unread > 0 {
            name_style = Style::default().fg(Color::Yellow);
        }
        // Unread count in yellow, then mentions in magenta: `#general 5 @2`.
        let unread = if b.unread > 0 { format!(" {}", b.unread) } else { String::new() };
        let mentions = if b.mentions > 0 { format!(" @{}", b.mentions) } else { String::new() };
        let badge_w = unread.width() + mentions.width();
        let body = format::truncate(&format!("{indent}{name}"), inner_w.saturating_sub(4 + badge_w));
        let mut spans = vec![
            Span::styled(num, Style::default().fg(Color::DarkGray)),
            Span::raw(" "),
            Span::styled(body, name_style),
            Span::styled(unread, Style::default().fg(Color::Yellow)),
            Span::styled(mentions, Style::default().fg(MENTION).add_modifier(Modifier::BOLD)),
        ];
        if i == app.cur {
            for s in spans.iter_mut() {
                s.style = s.style.bg(Color::Indexed(238));
            }
            let used: usize = spans.iter().map(|s| s.content.width()).sum();
            spans.push(Span::styled(" ".repeat(inner_w.saturating_sub(used)), Style::default().bg(Color::Indexed(238))));
        }
        lines.push(Line::from(spans));
    }
    let p = Paragraph::new(lines).block(
        Block::default().borders(Borders::RIGHT).border_style(Style::default().fg(Color::DarkGray)),
    );
    f.render_widget(p, area);
}

fn line_ctx<'a>(app: &'a App, parent: Option<(&'a str, &'a str)>, error: bool, no_quote: bool) -> LineCtx<'a> {
    LineCtx {
        show_ids: app.show_ids,
        tz_offset_secs: app.tz_offset_secs,
        time_fmt: &app.cfg.timestamp,
        nick_w: app.cfg.nick_width,
        parent,
        error,
        no_quote,
        tag: None,
    }
}

/// Render `entries` into rows, each with what a click on it means.
fn render_entries(
    entries: &[Entry],
    lookup: &HashMap<MsgId, (String, String)>,
    app: &App,
    width: usize,
    no_quote: bool,
) -> Vec<(Line<'static>, RowHit)> {
    let mut out = Vec::new();
    for e in entries {
        if e.raw {
            out.push((Line::styled(e.line.text.clone(), Style::default().fg(RAVEN)), RowHit::default()));
            continue;
        }
        let parent = e.line.reply_to.and_then(|p| lookup.get(&p)).map(|(n, t)| (n.as_str(), t.as_str()));
        let ctx = line_ctx(app, parent, e.error, no_quote);
        let hit = RowHit {
            id: e.line.id,
            nick: (e.line.from.is_some()).then(|| e.line.nick.clone()),
            buffer: Some(e.line.buffer.clone()),
        };
        out.extend(format::format_line(&e.line, &ctx, width).into_iter().map(|l| (l, hit.clone())));
    }
    out
}

fn lookup_of<'a>(lines: impl Iterator<Item = &'a ChatLine>) -> HashMap<MsgId, (String, String)> {
    lines.filter_map(|l| l.id.map(|id| (id, (l.nick.clone(), l.text.clone())))).collect()
}

fn dim_rule(text: &str, width: usize) -> Line<'static> {
    Line::styled(format!("{text:─<width$}"), Style::default().fg(Color::DarkGray))
}

fn draw_chat(f: &mut Frame, app: &mut App, area: Rect, hit: &mut HitMap) {
    let width = area.width as usize;
    let height = area.height as usize;
    app.chat_height = height;
    let b = app.current();

    let rows: Vec<(Line<'static>, RowHit)> = if let Some(s) = &app.search {
        let mut rows = Vec::new();
        for l in &s.results {
            let title = app.title_of(&l.buffer);
            let ctx = LineCtx { tag: Some(&title), no_quote: true, ..line_ctx(app, None, false, true) };
            let h = RowHit { id: l.id, nick: None, buffer: Some(l.buffer.clone()) };
            rows.extend(format::format_line(l, &ctx, width).into_iter().map(|x| (x, h.clone())));
        }
        // Newest first reads top-down, so no bottom anchoring games: show from the top.
        rows.truncate(height);
        rows
    } else if let Some(t) = &app.thread {
        let entries: Vec<Entry> = t
            .lines
            .iter()
            .map(|l| Entry { line: l.clone(), error: false, raw: false, local: false })
            .collect();
        let lookup = lookup_of(t.lines.iter());
        let mut rows = render_entries(&entries[..1.min(entries.len())], &lookup, app, width, true);
        rows.push((dim_rule("── replies ", width), RowHit::default()));
        if entries.len() > 1 {
            rows.extend(render_entries(&entries[1..], &lookup, app, width, true));
        }
        rows
    } else {
        let lookup = lookup_of(b.lines.iter().map(|e| &e.line));
        let mut rows = render_entries(&b.lines, &lookup, app, width, false);
        if b.info.id != BufferId::Status && !b.lines.is_empty() {
            let marker = if b.exhausted { "── start of history " } else { "── PgUp for older history " };
            rows.insert(0, (dim_rule(marker, width), RowHit::default()));
        }
        rows
    };

    let overlay = app.thread.is_some() || app.search.is_some();
    let scroll = if overlay { 0 } else { b.scroll };
    let max_scroll = rows.len().saturating_sub(height);
    let scroll = scroll.min(max_scroll);
    let end = rows.len() - scroll;
    let start = end.saturating_sub(height);
    let mut visible: Vec<(Line<'static>, RowHit)> = rows[start..end].to_vec();
    hit.at_top = !overlay && start == 0;
    // Anchor to the bottom like an IRC client (search results read top-down instead).
    if visible.len() < height && app.search.is_none() {
        let mut pad = vec![(Line::raw(""), RowHit::default()); height - visible.len()];
        pad.append(&mut visible);
        visible = pad;
    }
    if scroll > 0
        && let Some(last) = visible.last_mut()
    {
        *last = (
            Line::styled(
                format!(" -- more ({scroll} rows below, PgDn) --"),
                Style::default().fg(Color::Black).bg(Color::Yellow),
            ),
            RowHit::default(),
        );
    }
    let ctx = line_ctx(app, None, false, false);
    let time_w = ctx.time_w() as u16;
    hit.nick_cols = (area.x + time_w, area.x + time_w + app.cfg.nick_width as u16);
    hit.id_col_x = (app.show_ids && width >= ctx.prefix_w() + 30)
        .then(|| area.x + area.width.saturating_sub(format::ID_CHARS as u16));
    hit.chat_rows = visible.iter().map(|(_, h)| h.clone()).collect();
    let lines: Vec<Line<'static>> = visible.into_iter().map(|(l, _)| l).collect();
    f.render_widget(Paragraph::new(lines), area);
    app.bufs[app.cur].scroll = scroll;
}

fn draw_nicklist(f: &mut Frame, app: &App, area: Rect) {
    let inner_w = area.width.saturating_sub(1) as usize;
    let mut lines = vec![Line::styled(
        format!("{} nicks", app.nicklist.len()),
        Style::default().fg(Color::DarkGray),
    )];
    for m in &app.nicklist {
        let prefix = if m.op { "@" } else { " " };
        let nick = format::clean(&m.nick);
        let mut st = Style::default().fg(nick_color(&nick));
        if m.is_me {
            st = st.add_modifier(Modifier::BOLD);
        }
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::default().fg(Color::LightGreen).add_modifier(Modifier::BOLD)),
            Span::styled(format::truncate(&nick, inner_w.saturating_sub(1)), st),
        ]));
    }
    let p = Paragraph::new(lines)
        .block(Block::default().borders(Borders::LEFT).border_style(Style::default().fg(Color::DarkGray)));
    f.render_widget(p, area);
}

/// Hotlist entries for the status bar: buffers with activity, mentions first, then by
/// buffer number. `(number, title, unread, mentions)`.
pub fn hotlist(app: &App) -> Vec<(usize, String, usize, usize)> {
    let mut v: Vec<(usize, String, usize, usize)> = app
        .bufs
        .iter()
        .enumerate()
        .filter(|(i, b)| *i != app.cur && (b.unread > 0 || b.mentions > 0 || b.highlight))
        .map(|(i, b)| (i + 1, format::clean(&b.info.title), b.unread, b.mentions.max(b.highlight as usize)))
        .collect();
    v.sort_by(|a, b| (b.3 > 0).cmp(&(a.3 > 0)).then(a.0.cmp(&b.0)));
    v
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let dim = Style::default().fg(Color::Gray).bg(BAR_BG);
    let br = Style::default().fg(Color::Cyan).bg(BAR_BG);
    let b = app.current();
    let mut spans = vec![
        Span::styled("[", br),
        Span::styled(chrono::Local::now().format("%H:%M").to_string(), dim),
        Span::styled("] ", br),
    ];
    if let Some(n) = b.info.id.network().and_then(|n| app.net_info(n)) {
        spans.push(Span::styled("[", br));
        spans.push(Span::styled(
            format!("{}{}", if n.i_am_op { "@" } else { "" }, n.my_nick),
            Style::default().fg(nick_color(&n.my_nick)).bg(BAR_BG),
        ));
        spans.push(Span::styled(format!(" on {}", format::clean(&n.name)), dim));
        spans.push(Span::styled("] ", br));
    }
    spans.push(Span::styled("[", br));
    spans.push(Span::styled(
        format!("{}:{}", app.cur + 1, format::clean(&b.info.title)),
        Style::default().fg(Color::White).bg(BAR_BG),
    ));
    spans.push(Span::styled("] ", br));
    if !app.offline.is_empty() {
        let s = if app.offline.len() == 1 { "server" } else { "servers" };
        spans.push(Span::styled(
            format!("[offline: {} {s}] ", app.offline.len()),
            Style::default().fg(Color::White).bg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    }
    let act = hotlist(app);
    if !act.is_empty() {
        spans.push(Span::styled("[Act: ", br));
        for (k, (n, title, unread, mentions)) in act.iter().enumerate() {
            if k > 0 {
                spans.push(Span::styled(", ", dim));
            }
            let st = if *mentions > 0 {
                Style::default().fg(MENTION).bg(BAR_BG).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Yellow).bg(BAR_BG)
            };
            let short = format::truncate(title, 12);
            let count = match (*unread, *mentions) {
                (_, m) if m > 0 => format!("({m}@)"),
                (u, _) if u > 0 => format!("({u})"),
                _ => String::new(),
            };
            spans.push(Span::styled(format!("{n}:{short}{count}"), st));
        }
        spans.push(Span::styled("] ", br));
    }
    if app.thread.is_some() {
        spans.push(Span::styled("[thread] ", Style::default().fg(Color::Yellow).bg(BAR_BG)));
    }
    if app.search.is_some() {
        spans.push(Span::styled("[search] ", Style::default().fg(Color::Yellow).bg(BAR_BG)));
    }
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    spans.push(Span::styled(" ".repeat((area.width as usize).saturating_sub(used)), dim));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_input(f: &mut Frame, app: &App, area: Rect) {
    let nick = app
        .my_nick(app.current().info.id.network())
        .map(str::to_string)
        .unwrap_or_else(|| "rainshadow".into());
    let prompt = format!("[{nick}] ");
    let pw = prompt.width();
    let before: String = app.input.chars().take(app.cursor).collect();
    let cur_x = pw + before.width();
    // Scroll horizontally so the cursor stays visible.
    let avail = (area.width as usize).saturating_sub(pw + 1).max(1);
    let skip = (before.width()).saturating_sub(avail);
    let shown: String = {
        let mut w = 0;
        app.input
            .chars()
            .skip_while(|c| {
                if w < skip {
                    w += unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
                    true
                } else {
                    false
                }
            })
            .collect()
    };
    let line = Line::from(vec![
        Span::styled(prompt, Style::default().fg(nick_color(&nick)).add_modifier(Modifier::BOLD)),
        Span::raw(shown),
    ]);
    f.render_widget(Paragraph::new(line), area);
    let x = area.x + (cur_x - skip).min(area.width.saturating_sub(1) as usize) as u16;
    f.set_cursor_position(Position::new(x, area.y));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Store;
    use crate::fake::{FakeBackend, WATCH_BACKLOG};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::sync::Arc;

    const T0: u64 = 1_765_000_000_000;

    fn screen(term: &Terminal<TestBackend>) -> Vec<String> {
        let buf = term.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                let mut s = String::new();
                for x in 0..buf.area.width {
                    s.push_str(buf[(x, y)].symbol());
                }
                s
            })
            .collect()
    }

    async fn setup_with(fake: FakeBackend, store: Store) -> (App, Terminal<TestBackend>, tokio::sync::broadcast::Receiver<rainshadow_core::Event>, FakeBackend) {
        let rx = crate::backend::Backend::subscribe(&fake);
        let app = App::new(Arc::new(fake.clone()), 0, store).await;
        let term = Terminal::new(TestBackend::new(120, 30)).unwrap();
        (app, term, rx, fake)
    }

    async fn setup() -> (App, Terminal<TestBackend>, tokio::sync::broadcast::Receiver<rainshadow_core::Event>, FakeBackend) {
        setup_with(FakeBackend::new(T0, false), Store::new(None)).await
    }

    async fn render(app: &mut App, term: &mut Terminal<TestBackend>) -> Vec<String> {
        app.sync().await;
        term.draw(|f| draw(f, app)).unwrap();
        screen(term)
    }

    fn find(s: &[String], needle: &str) -> bool {
        s.iter().any(|l| l.contains(needle))
    }

    fn row_of(s: &[String], needle: &str) -> Option<u16> {
        s.iter().position(|l| l.contains(needle)).map(|y| y as u16)
    }

    fn type_line(app: &mut App, text: &str) -> Option<String> {
        for c in text.chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    }

    fn click(app: &mut App, x: u16, y: u16) {
        app.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE });
    }

    fn wheel_up(app: &mut App, x: u16, y: u16) {
        app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: x, row: y, modifiers: KeyModifiers::NONE });
    }

    fn pos(app: &App, title: &str) -> usize {
        app.bufs.iter().position(|b| b.info.title == title).unwrap()
    }

    #[tokio::test]
    async fn startup_shows_raven_and_buffers() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "r a i n s h a d o w"), "{}", s.join("\n"));
        assert!(find(&s, "⣿⣿⣭⣿⣿"), "raven's eye row: {}", s.join("\n"));
        assert!(find(&s, " 1. status"));
        assert!(find(&s, "corvidae"));
        assert!(find(&s, "  #nest +i"));
        assert!(find(&s, "  muninn"));
        assert!(find(&s, "night-watch"));
        assert!(find(&s, "[rainshadow] "));
        // On a network already: no first-run guide.
        assert!(!find(&s, "first steps"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn buffer_list_and_hotlist_show_unread_and_mentions() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // #general starts with 2 unread, 1 of them a mention.
        assert!(find(&s, "  #general 2 @1"), "{all}");
        assert!(find(&s, "[Act: 3:#general(1@)]"), "{all}");
    }

    #[tokio::test]
    async fn channel_view_layout() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // title/topic bar
        assert!(s[0].contains("#general: Nevermore"), "{all}");
        // nick list with ops
        assert!(find(&s, "@huginn") && find(&s, "@muninn") && find(&s, " corvus"), "{all}");
        // reply quote, thread marker, action, notice, reaction, ids
        assert!(find(&s, "↳ muninn: has anyone seen"), "{all}");
        assert!(find(&s, "[2 replies]"), "{all}");
        assert!(find(&s, "* │ lenore caws approvingly"), "{all}");
        assert!(find(&s, "--> │ huginn joined #general"), "{all}");
        assert!(find(&s, "start of history"), "{all}");
        // (wide glyphs occupy two cells in the test buffer)
        assert!(find(&s, "[🪶") && find(&s, " 2]"), "{all}");
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        assert!(find(&s, &format!(" {}", &root.to_hex()[..6])), "{all}");
        // status bar and prompt
        assert!(find(&s, "[@huginn on corvidae]"), "{all}");
        assert!(s[29].starts_with("[huginn] "), "{all}");
        // the mention was cleared by viewing it
        assert!(find(&s, "  #general  ") || find(&s, "  #general │"), "{all}");
    }

    #[tokio::test]
    async fn send_reply_thread_and_unread() {
        let (mut app, mut term, mut rx, fake) = setup().await;
        app.switch_to(pos(&app, "#general"));

        let line = type_line(&mut app, "hello flock").unwrap();
        app.submit(&line).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "huginn │ hello flock"), "{}", s.join("\n"));

        // reply by msgid prefix, then open the thread
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        let p = &root.to_hex()[..6];
        app.submit(&format!("/reply {p} checking now")).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[3 replies]"), "{}", s.join("\n"));
        app.submit(&format!("/thread {p}")).await;
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("thread in #general"), "{}", s.join("\n"));
        assert!(find(&s, "── replies"));
        assert!(find(&s, "checking now"));
        // typing in a thread replies to its root
        app.submit("in thread").await;
        app.drain(&mut rx);
        assert_eq!(app.thread.as_ref().unwrap().lines.len(), 5);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.thread.is_none());

        // my own message elsewhere isn't unread; someone else's is
        app.submit("/msg muninn ping").await;
        app.drain(&mut rx);
        let q = pos(&app, "muninn");
        assert_eq!(app.bufs[q].unread, 0);
        let qid = app.bufs[q].info.id.clone();
        fake.inject(&qid, "muninn", "pong");
        app.drain(&mut rx);
        assert_eq!(app.bufs[q].unread, 1);
        // every incoming query line counts as a mention (core semantics)
        assert_eq!(app.bufs[q].mentions, 1);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "muninn(1@)"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn mention_rings_and_flashes() {
        let (mut app, mut term, mut rx, fake) = setup().await;
        let w = app.bufs[pos(&app, "#general")].info.id.clone();
        fake.inject(&w, "corvus", "huginn, the drop is full");
        app.drain(&mut rx);
        assert!(app.take_bell());
        assert!(!app.take_bell(), "bell is one-shot");
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("◆ mention · corvus in #general: huginn, the drop is full"), "{}", s[0]);
        // A plain message: no bell.
        fake.inject(&w, "corvus", "nothing to see");
        app.drain(&mut rx);
        assert!(!app.take_bell());
        // Bell off.
        app.submit("/set bell off").await;
        fake.inject(&w, "corvus", "huginn again");
        app.drain(&mut rx);
        assert!(!app.take_bell());
    }

    #[tokio::test]
    async fn join_create_part_and_errors() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/join #lore").await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "#lore");
        app.submit("/join #rooftop").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert_eq!(app.current().info.title, "#rooftop");
        assert!(find(&s, "huginn created #rooftop"), "{}", s.join("\n"));
        app.submit("/part").await;
        app.drain(&mut rx);
        assert!(!app.bufs.iter().any(|b| b.info.title == "#rooftop"));
        app.submit("/frob").await;
        app.submit("/reply ffff nope").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "!! │ unknown command /frob"), "{}", s.join("\n"));
        assert!(find(&s, "no message matches"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn buffer_keys_and_history() {
        let (mut app, _term, _rx, _f) = setup().await;
        app.on_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::ALT));
        assert_eq!(app.cur, 2);
        app.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert_eq!(app.cur, 3);
        app.on_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        app.on_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(app.cur, 1);
        type_line(&mut app, "/ids");
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.input, "/ids");
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.input, "");
    }

    #[tokio::test]
    async fn pgup_at_the_top_pages_in_older_history() {
        let dir = std::env::temp_dir().join(format!("rainshadow-tui-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(crate::config::CONF_FILE), "history = 50\n").unwrap();
        let (mut app, mut term, _rx, _f) = setup_with(FakeBackend::new(T0, false), Store::new(Some(dir.clone()))).await;
        app.switch_to(pos(&app, "#watch"));
        let s = render(&mut app, &mut term).await;
        assert_eq!(app.current().lines.len(), 50);
        assert!(!app.current().exhausted);
        assert!(find(&s, "all quiet on the wall"), "{}", s.join("\n"));
        // Page up until the top of what's loaded, then once more loads an older page.
        for _ in 0..20 {
            app.on_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
            render(&mut app, &mut term).await;
        }
        assert!(app.current().lines.len() > 50, "older lines loaded: {}", app.current().lines.len());
        // The wheel at the top keeps paging, all the way to the start.
        for _ in 0..400 {
            wheel_up(&mut app, 40, 10);
            render(&mut app, &mut term).await;
            if app.current().exhausted {
                break;
            }
        }
        assert!(app.current().exhausted);
        assert_eq!(app.current().lines.len(), WATCH_BACKLOG + 1);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "start of history") && find(&s, "watch log 1:"), "{}", s.join("\n"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn search_view_and_click_to_jump() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.submit("/search GroupInfo").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(s[0].contains("search \"GroupInfo\" in all buffers · 1 match,"), "{all}");
        assert!(find(&s, "[#general] huginn: can you look at the GroupInfo"), "{all}");
        assert!(find(&s, "[search]"), "{all}");
        let y = row_of(&s, "[#general]").unwrap();
        click(&mut app, 40, y);
        assert!(app.search.is_none());
        assert_eq!(app.current().info.title, "#general");
        // scoped search and no-match
        app.submit("/search -here nevermore-not-here").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "no matches for \"nevermore-not-here\""), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn mouse_switches_buffers_and_starts_replies() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let s = render(&mut app, &mut term).await;
        let y = row_of(&s, "  #general").unwrap();
        click(&mut app, 3, y);
        assert_eq!(app.current().info.title, "#general");
        let s = render(&mut app, &mut term).await;
        // click a msgid (right-hand column)
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        let hex6 = root.to_hex()[..6].to_string();
        let y = row_of(&s, &hex6).unwrap();
        let x = s[y as usize].find(&hex6).unwrap();
        // byte offset → column: rows are ASCII up to there except box-drawing chars
        let col = s[y as usize][..x].chars().count() as u16;
        click(&mut app, col + 1, y);
        assert_eq!(app.input, format!("/reply {hex6} "));
        // click a nick in the nick list inserts it
        app.input.clear();
        app.cursor = 0;
        let ny = row_of(&s, "@muninn").unwrap();
        let nx = s[ny as usize].find("@muninn").unwrap();
        click(&mut app, s[ny as usize][..nx].chars().count() as u16 + 2, ny);
        assert_eq!(app.input, "muninn: ");
    }

    #[tokio::test]
    async fn list_kick_leave_pending_invites() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/list").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "channels on corvidae (3):"), "{all}");
        assert!(find(&s, "    channel   mode  users  topic"), "{all}");
        assert!(find(&s, "* #nest     +i       2  ops only"), "{all}");

        app.submit("/kick poe flapping").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "poe was removed from #general by huginn"), "{}", s.join("\n"));
        assert!(find(&s, "removed poe: flapping"), "{}", s.join("\n"));
        assert!(!app.nicklist.iter().any(|m| m.nick == "poe"), "poe left the nick list");

        app.submit("/network pending").await;
        app.submit("/network invites").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "9a1f03c2b7d4e6f0  as huginn"), "{all}");
        assert!(find(&s, "51c2a0e9d3b4f718  used"), "{all}");
        assert!(find(&s, "c0ffee4b1d2a3e5f  open"), "{all}");
        app.submit("/network revoke 51c2a0e9d3b4f718").await;
        app.submit("/network revoke c0ffee4b1d2a3e5f").await;
        app.submit("/network cancel 9a1f03c2b7d4e6f0").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "already used"), "{all}");
        assert!(find(&s, "invite c0ffee4b1d2a3e5f revoked"), "{all}");
        assert!(find(&s, "stopped waiting on join 9a1f03c2b7d4e6f0"), "{all}");

        // leave needs confirming
        app.submit("/network leave").await;
        app.drain(&mut rx);
        assert!(app.nets.iter().any(|n| n.name == "corvidae"));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "run /network leave again"), "{}", s.join("\n"));
        app.submit("/network leave").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(!app.nets.iter().any(|n| n.name == "corvidae"));
        assert!(!find(&s, "#general"), "{}", s.join("\n"));
        assert!(find(&s, "night-watch"));
    }

    #[tokio::test]
    async fn first_run_guide_and_grouped_help() {
        let (mut app, mut term, mut rx, _f) = setup_with(FakeBackend::empty(T0, false), Store::new(None)).await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "first steps"), "{all}");
        assert!(find(&s, "→ 1. add a server:"), "{all}");
        app.submit("/server add http://127.0.0.1:7878 tok").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "next: /network create"), "{}", s.join("\n"));
        app.submit("/network create ravenmoot alice").await;
        app.drain(&mut rx);
        app.submit("/help").await;
        // Longer than a screen; check the buffer, then that the end is what's shown.
        let texts: Vec<(String, String)> =
            app.current().lines.iter().map(|e| (e.line.nick.clone(), e.line.text.clone())).collect();
        for g in ["getting started", "channels and queries", "moderation and membership", "client", "keys"] {
            assert!(texts.iter().any(|(n, t)| n == "==" && t == g), "group {g}: {texts:?}");
        }
        assert!(texts.iter().any(|(_, t)| t.contains("/set [<key> <value>]")), "{texts:?}");
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "/help <command> shows an example"), "{}", s.join("\n"));
        assert!(find(&s, "== │ keys"), "{}", s.join("\n"));
        app.submit("/help kick").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "e.g. /kick mallory #general spam"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn settings_change_layout_and_persist() {
        let dir = std::env::temp_dir().join(format!("rainshadow-tui-set-{}", std::process::id()));
        let store = Store::new(Some(dir.clone()));
        let (mut app, mut term, _rx, _f) = setup_with(FakeBackend::new(T0, false), store.clone()).await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/set timestamp %H:%M:%S").await;
        app.submit("/set nick_width 8").await;
        app.submit("/set mouse off").await;
        assert_eq!(app.mouse_changed, Some(false));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "timestamp = %H:%M:%S (saved)"), "{all}");
        // 8-wide nick column, seconds in the time column
        assert!(s.iter().any(|l| l.contains(":") && l.contains("  muninn │ has anyone")), "{all}");
        app.submit("/set nick_width 99").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "bad value \"99\" for nick_width"), "{}", s.join("\n"));
        // reopen: settings and last buffer come back
        drop(app);
        let (app2, _t, _r, _f2) = setup_with(FakeBackend::new(T0, false), store).await;
        assert_eq!(app2.cfg.timestamp, "%H:%M:%S");
        assert_eq!(app2.cfg.nick_width, 8);
        assert!(!app2.cfg.mouse);
        assert_eq!(app2.current().info.title, "#general");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn new_events_update_the_view() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.on_event(rainshadow_core::Event::ServerStatus { url: "http://127.0.0.1:7878".into(), reachable: false, last_ok_ms: None });
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[offline: 1 server]"), "{}", s.join("\n"));
        assert!(find(&s, "can't reach http://127.0.0.1:7878"), "{}", s.join("\n"));
        app.on_event(rainshadow_core::Event::ServerStatus { url: "http://127.0.0.1:7878".into(), reachable: true, last_ok_ms: Some(1) });
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "[offline"), "{}", s.join("\n"));
        assert!(find(&s, "is reachable again"));
        // NetworkUpdated renames the network buffer
        let mut info = app.nets.iter().find(|n| n.name == "night-watch").unwrap().clone();
        info.name = "night-shift".into();
        app.on_event(rainshadow_core::Event::NetworkUpdated(info));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "night-shift"), "{}", s.join("\n"));
    }

    /// `cargo test -p rainshadow-tui dump -- --ignored --nocapture` prints the screens.
    #[tokio::test]
    #[ignore]
    async fn dump() {
        let (mut app, mut term, _rx, _f) = setup().await;
        println!("{}", render(&mut app, &mut term).await.join("\n"));
        app.switch_to(pos(&app, "#general"));
        println!("{}", render(&mut app, &mut term).await.join("\n"));
        app.submit("/list").await;
        println!("{}", render(&mut app, &mut term).await.join("\n"));
    }
}
