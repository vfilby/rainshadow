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
use rookery_core::{BufferId, ChatLine, MsgId};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Entry};
use crate::format::{self, LineCtx, nick_color};

pub const BUFLIST_W: u16 = 22;
pub const NICKLIST_W: u16 = 18;

const BAR_BG: Color = Color::Indexed(236);
const TITLE_BG: Color = Color::Indexed(24);
const RAVEN: Color = Color::Indexed(105);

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

    draw_title(f, app, rows[0]);
    draw_buflist(f, app, main[0]);
    draw_chat(f, app, main[1]);
    if show_nicks {
        draw_nicklist(f, app, main[2]);
    }
    draw_status(f, app, rows[2]);
    draw_input(f, app, rows[3]);
}

fn draw_title(f: &mut Frame, app: &App, area: Rect) {
    let b = app.current();
    let text = match &app.thread {
        Some(t) => {
            let root_nick = t.lines.first().map(|l| l.nick.as_str()).unwrap_or("?");
            format!(
                " thread in {} · started by {} · {} replies · Esc to close",
                b.info.title,
                root_nick,
                t.lines.len().saturating_sub(1)
            )
        }
        None => match (&b.info.id, &b.info.topic) {
            (BufferId::Status, _) => format!(" rookery v{} · status", env!("CARGO_PKG_VERSION")),
            (_, Some(t)) if !t.is_empty() => format!(" {}: {}", b.info.title, t),
            (BufferId::Query { .. }, _) => format!(" query with {} · end-to-end encrypted (MLS, X-Wing)", b.info.title),
            _ => format!(" {}", b.info.title),
        },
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
            name_style = Style::default().fg(Color::LightMagenta).add_modifier(Modifier::BOLD);
        } else if b.unread > 0 {
            name_style = Style::default().fg(Color::Yellow);
        }
        let badge = if b.unread > 0 { format!(" ({})", b.unread) } else { String::new() };
        let body = format::truncate(&format!("{indent}{name}"), inner_w.saturating_sub(4 + badge.width()));
        let mut spans = vec![
            Span::styled(num, Style::default().fg(Color::DarkGray)),
            Span::raw(" "),
            Span::styled(body, name_style),
            Span::styled(badge, name_style),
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

/// Render the visible chat rows for `entries`.
fn render_entries(
    entries: &[Entry],
    lookup: &HashMap<MsgId, (String, String)>,
    app: &App,
    net_nick: Option<&str>,
    width: usize,
    no_quote: bool,
) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for e in entries {
        if e.raw {
            out.push(Line::styled(e.line.text.clone(), Style::default().fg(RAVEN)));
            continue;
        }
        let parent = e.line.reply_to.and_then(|p| lookup.get(&p)).map(|(n, t)| (n.as_str(), t.as_str()));
        let ctx = LineCtx {
            show_ids: app.show_ids,
            tz_offset_secs: app.tz_offset_secs,
            my_nick: net_nick,
            parent,
            error: e.error,
            no_quote,
        };
        out.extend(format::format_line(&e.line, &ctx, width));
    }
    out
}

fn lookup_of<'a>(lines: impl Iterator<Item = &'a ChatLine>) -> HashMap<MsgId, (String, String)> {
    lines.filter_map(|l| l.id.map(|id| (id, (l.nick.clone(), l.text.clone())))).collect()
}

fn draw_chat(f: &mut Frame, app: &mut App, area: Rect) {
    let width = area.width as usize;
    let height = area.height as usize;
    app.chat_height = height;
    let b = app.current();
    let net_nick = app.my_nick(b.info.id.network()).map(str::to_string);

    let rows = match &app.thread {
        Some(t) => {
            let entries: Vec<Entry> =
                t.lines.iter().map(|l| Entry { line: l.clone(), error: false, raw: false }).collect();
            let lookup = lookup_of(t.lines.iter());
            let mut rows = render_entries(&entries[..1.min(entries.len())], &lookup, app, net_nick.as_deref(), width, true);
            rows.push(Line::styled(
                format!("{:─<w$}", "── replies ", w = width),
                Style::default().fg(Color::DarkGray),
            ));
            if entries.len() > 1 {
                rows.extend(render_entries(&entries[1..], &lookup, app, net_nick.as_deref(), width, true));
            }
            rows
        }
        None => {
            let lookup = lookup_of(b.lines.iter().map(|e| &e.line));
            render_entries(&b.lines, &lookup, app, net_nick.as_deref(), width, false)
        }
    };

    let scroll = if app.thread.is_some() { 0 } else { b.scroll };
    let max_scroll = rows.len().saturating_sub(height);
    let scroll = scroll.min(max_scroll);
    let end = rows.len() - scroll;
    let start = end.saturating_sub(height);
    let mut visible: Vec<Line<'static>> = rows[start..end].to_vec();
    // Anchor to the bottom like an IRC client.
    if visible.len() < height {
        let mut pad = vec![Line::raw(""); height - visible.len()];
        pad.append(&mut visible);
        visible = pad;
    }
    if scroll > 0
        && let Some(last) = visible.last_mut() {
            *last = Line::styled(
                format!(" -- more ({scroll} rows below, PgDn) --"),
                Style::default().fg(Color::Black).bg(Color::Yellow),
            );
        }
    f.render_widget(Paragraph::new(visible), area);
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
    let act: Vec<(usize, bool)> = app
        .bufs
        .iter()
        .enumerate()
        .filter(|(_, b)| b.unread > 0 || b.highlight)
        .map(|(i, b)| (i + 1, b.highlight))
        .collect();
    if !act.is_empty() {
        spans.push(Span::styled("[Act: ", br));
        for (k, (n, hl)) in act.iter().enumerate() {
            if k > 0 {
                spans.push(Span::styled(",", dim));
            }
            let st = if *hl {
                Style::default().fg(Color::LightMagenta).bg(BAR_BG).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Yellow).bg(BAR_BG)
            };
            spans.push(Span::styled(n.to_string(), st));
        }
        spans.push(Span::styled("] ", br));
    }
    if app.thread.is_some() {
        spans.push(Span::styled("[thread] ", Style::default().fg(Color::Yellow).bg(BAR_BG)));
    }
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    spans.push(Span::styled(" ".repeat((area.width as usize).saturating_sub(used)), dim));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_input(f: &mut Frame, app: &App, area: Rect) {
    let nick = app
        .my_nick(app.current().info.id.network())
        .map(str::to_string)
        .unwrap_or_else(|| "rookery".into());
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
    use crate::fake::FakeBackend;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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

    async fn setup() -> (App, Terminal<TestBackend>, tokio::sync::broadcast::Receiver<rookery_core::Event>, FakeBackend) {
        let fake = FakeBackend::new(T0, false);
        let rx = crate::backend::Backend::subscribe(&fake);
        let app = App::new(Arc::new(fake.clone()), 0).await;
        let term = Terminal::new(TestBackend::new(120, 30)).unwrap();
        (app, term, rx, fake)
    }

    async fn render(app: &mut App, term: &mut Terminal<TestBackend>) -> Vec<String> {
        app.sync().await;
        term.draw(|f| draw(f, app)).unwrap();
        screen(term)
    }

    fn find(s: &[String], needle: &str) -> bool {
        s.iter().any(|l| l.contains(needle))
    }

    #[tokio::test]
    async fn startup_shows_raven_and_buffers() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "r o o k e r y"), "{}", s.join("\n"));
        assert!(find(&s, "████▄████"), "raven's eye row: {}", s.join("\n"));
        assert!(find(&s, " 1. status"));
        assert!(find(&s, "corvidae"));
        assert!(find(&s, "  #general"));
        assert!(find(&s, "  #nest +i"));
        assert!(find(&s, "  muninn"));
        assert!(find(&s, "night-watch"));
        assert!(find(&s, "[rookery] "));
    }

    #[tokio::test]
    async fn channel_view_layout() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let general = app.bufs.iter().position(|b| b.info.title == "#general").unwrap();
        app.switch_to(general);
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
        // (wide glyphs occupy two cells in the test buffer)
        assert!(find(&s, "[🪶") && find(&s, " 2]"), "{all}");
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        assert!(find(&s, &format!(" {}", &root.to_hex()[..6])), "{all}");
        // status bar and prompt
        assert!(find(&s, "[@huginn on corvidae]"), "{all}");
        assert!(s[29].starts_with("[huginn] "), "{all}");
    }

    #[tokio::test]
    async fn send_reply_thread_and_unread() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        let general = app.bufs.iter().position(|b| b.info.title == "#general").unwrap();
        app.switch_to(general);

        for c in "hello flock".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let line = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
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

        // activity in another buffer marks it unread
        app.submit("/msg muninn ping").await;
        app.drain(&mut rx);
        let q = app.bufs.iter().position(|b| b.info.title == "muninn").unwrap();
        assert_eq!(app.bufs[q].unread, 1);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[Act: "), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn join_create_part_and_errors() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        let general = app.bufs.iter().position(|b| b.info.title == "#general").unwrap();
        app.switch_to(general);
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
        for c in "/ids".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.input, "/ids");
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.input, "");
    }

    /// `cargo test -p rookery-tui dump -- --ignored --nocapture` prints the screens.
    #[tokio::test]
    #[ignore]
    async fn dump() {
        let (mut app, mut term, _rx, _f) = setup().await;
        println!("{}", render(&mut app, &mut term).await.join("\n"));
        let general = app.bufs.iter().position(|b| b.info.title == "#general").unwrap();
        app.switch_to(general);
        println!("{}", render(&mut app, &mut term).await.join("\n"));
    }
}
