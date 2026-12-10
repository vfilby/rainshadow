//! Weechat-style layout:
//!
//! ```text
//! ┌ ⚠ offline banner (only while a server is unreachable) ───────────────────┐
//! ┌ title / topic ────────────────────────────────────────────────────────────┐
//! │ buffers  │ chat                          │ thread (when open)  │ members* │
//! ├ status bar  [N users ▸] ──────────────────────────────────────────────────┤
//! │ [nick] input            ([nick → thread] while the thread has the input)  │
//! ```
//! `*` the member panel opens with F3, `/names` or a click on `[N users ▸]`.
//! Ctrl-K floats the command palette over the top of it all.

use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use rainshadow_core::{BufferId, ChatLine, LineState, MsgId};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Entry, HitMap, PaneHit, RowHit, THREAD_SPLIT_MIN_W};
use crate::format::{self, LineCtx, nick_color};

pub const BUFLIST_W: u16 = 22;
pub const NICKLIST_W: u16 = 20;

const BAR_BG: Color = Color::Indexed(236);
const TITLE_BG: Color = Color::Indexed(24);
const FLASH_BG: Color = Color::Indexed(125);
const SEL_BG: Color = Color::Indexed(237);
const OFFLINE_BG: Color = Color::Indexed(88);
const ONLINE_BG: Color = Color::Indexed(22);
const ACCENT: Color = Color::Indexed(105);
const MENTION: Color = Color::LightMagenta;

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let banner = app.banner();
    let mut cons = vec![];
    if banner.is_some() {
        cons.push(Constraint::Length(1));
    }
    cons.extend([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1), Constraint::Length(1)]);
    let rows = Layout::default().direction(Direction::Vertical).constraints(cons).split(area);
    let off = banner.is_some() as usize;
    if let Some((text, offline)) = &banner {
        draw_banner(f, text, *offline, rows[0]);
    }
    let (title_r, main_r, status_r, input_r) = (rows[off], rows[off + 1], rows[off + 2], rows[off + 3]);

    let show_nicks = app.show_nicks && app.current().info.id != BufferId::Status;
    let nick_col = show_nicks && main_r.width > BUFLIST_W + NICKLIST_W + 40;
    let mut cols = vec![Constraint::Length(BUFLIST_W), Constraint::Min(20)];
    if nick_col {
        cols.push(Constraint::Length(NICKLIST_W));
    }
    let main = Layout::default().direction(Direction::Horizontal).constraints(cols).split(main_r);

    // The thread pane sits beside the channel on a wide terminal, else replaces it.
    let center = main[1];
    let (chat_r, thread_r, split) = if app.thread.is_some() && app.search.is_none() {
        if center.width >= THREAD_SPLIT_MIN_W {
            let p = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Min(40), Constraint::Percentage(45)])
                .split(center);
            (Some(p[0]), Some(p[1]), true)
        } else {
            (None, Some(center), false)
        }
    } else {
        (Some(center), None, false)
    };

    let mut hit = HitMap { buflist: main[0], split, ..Default::default() };
    draw_title(f, app, title_r, split);
    draw_buflist(f, app, main[0], &mut hit);
    if let Some(r) = chat_r {
        hit.chat = r;
        draw_chat(f, app, r, &mut hit);
    }
    if let Some(r) = thread_r {
        draw_thread(f, app, r, split, &mut hit);
    }
    if show_nicks {
        let r = if nick_col {
            main[2]
        } else {
            // Narrow terminal: float over the right edge of the chat.
            let w = NICKLIST_W.min(center.width);
            Rect { x: center.x + center.width - w, y: center.y, width: w, height: center.height }
        };
        if !nick_col {
            f.render_widget(Clear, r);
        }
        draw_nicklist(f, app, r);
        hit.nicklist = Some(r);
    }
    draw_status(f, app, status_r, &mut hit);
    draw_input(f, app, input_r);
    draw_palette(f, app, area, &mut hit);
    app.hit = hit;
}

fn draw_banner(f: &mut Frame, text: &str, offline: bool, area: Rect) {
    let bg = if offline { OFFLINE_BG } else { ONLINE_BG };
    let t = format::truncate(&format::clean(text), area.width as usize);
    let pad = (area.width as usize).saturating_sub(t.width());
    let p = Paragraph::new(format!("{t}{}", " ".repeat(pad)))
        .style(Style::default().bg(bg).fg(Color::White).add_modifier(Modifier::BOLD));
    f.render_widget(p, area);
}

fn draw_title(f: &mut Frame, app: &App, area: Rect, split: bool) {
    if let Some(flash) = app.flash_text() {
        let text = format!(" ◆ mention · {flash}");
        let p = Paragraph::new(format::truncate(&format::clean(&text), area.width as usize))
            .style(Style::default().bg(FLASH_BG).fg(Color::White).add_modifier(Modifier::BOLD));
        f.render_widget(p, area);
        return;
    }
    let b = app.current();
    let bar = Style::default().bg(TITLE_BG).fg(Color::White);
    // Dev mode: the buffer's group ID and epoch right after its title.
    let title = match app.dev_marker(&b.info.id) {
        Some(m) => format!("{} [{m}]", b.info.title),
        None => b.info.title.clone(),
    };
    // A topic is markdown, like messages (one line of it).
    if app.search.is_none()
        && (app.thread.is_none() || split)
        && b.info.id != BufferId::Status
        && let Some(t) = b.info.topic.as_ref().filter(|t| !t.is_empty())
    {
        let first = format::clean(t).lines().next().unwrap_or("").to_string();
        let mut spans = vec![Span::styled(format!(" {}: ", format::clean(&title)), bar)];
        spans.extend(format::md_spans(&rainshadow_commands::markdown::inline(&first), bar));
        let spans = format::truncate_spans(spans, area.width as usize);
        f.render_widget(Paragraph::new(Line::from(spans)).style(bar), area);
        return;
    }
    let text = if let Some(s) = &app.search {
        let scope = s.scope.as_ref().map(|b| app.title_of(b)).unwrap_or_else(|| "all buffers".into());
        let n = s.results.len();
        let m = if n == 1 { "match" } else { "matches" };
        format!(" search {:?} in {scope} · {n} {m}, newest first · click one to go there · Esc to close", s.query)
    } else if let (Some(t), false) = (&app.thread, split) {
        // The thread has the whole chat area: say where it lives.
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
            (_, Some(t)) if !t.is_empty() => format!(" {title}: {t}"),
            (BufferId::Query { .. }, _) => format!(" query with {title} · end-to-end encrypted (MLS, X-Wing)"),
            _ => format!(" {title}"),
        }
    };
    let p = Paragraph::new(format::truncate(&format::clean(&text), area.width as usize))
        .style(Style::default().bg(TITLE_BG).fg(Color::White));
    f.render_widget(p, area);
}

fn draw_buflist(f: &mut Frame, app: &App, area: Rect, hit: &mut HitMap) {
    let inner_w = area.width.saturating_sub(1) as usize;
    // Rows: one per buffer, plus a "direct messages" divider above each network's DMs.
    let mut rows: Vec<(Line<'static>, Option<usize>)> = Vec::new();
    for (i, b) in app.bufs.iter().enumerate() {
        let first_dm = matches!(b.info.id, BufferId::Query { .. })
            && !app.bufs.get(i.wrapping_sub(1)).is_some_and(|p| matches!(p.info.id, BufferId::Query { .. }));
        if first_dm {
            rows.push((
                Line::styled(format::truncate("     direct messages", inner_w), Style::default().fg(Color::DarkGray)),
                None,
            ));
        }
        // A header above the first channel of each sidebar group.
        if let (BufferId::Channel { .. }, Some(g)) = (&b.info.id, &b.info.group) {
            let prev = app.bufs.get(i.wrapping_sub(1)).map(|p| crate::app::group_key(&p.info));
            if prev.as_deref() != Some(crate::app::group_key(&b.info).as_str()) {
                let text = format!("     {}", format::clean(g));
                rows.push((Line::styled(format::truncate(&text, inner_w), Style::default().fg(Color::DarkGray)), None));
            }
        }
        let indent = match b.info.id {
            BufferId::Status | BufferId::Network(_) => "",
            _ => "  ",
        };
        // A closed channel's title carries its tag (`#nest~n7edv4`): that marks it.
        let mut name = format::clean(&b.info.title);
        if b.info.invite_only {
            name.push_str(" (invite)");
        }
        let num = format!("{:>2}.", i + 1);
        let mut name_style = match b.info.id {
            BufferId::Network(_) => Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            BufferId::Status => Style::default().fg(ACCENT),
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
        rows.push((Line::from(spans), Some(i)));
    }
    // More buffers than rows: scroll so the current one stays in view.
    let h = area.height as usize;
    let cur_row = rows.iter().position(|(_, b)| *b == Some(app.cur)).unwrap_or(0);
    let skip = if rows.len() <= h || cur_row + 3 < h { 0 } else { (cur_row + 3 - h).min(rows.len() - h) };
    hit.buflist_rows = rows.iter().skip(skip).take(h).map(|(_, b)| *b).collect();
    let lines: Vec<Line<'static>> = rows.into_iter().skip(skip).take(h).map(|(l, _)| l).collect();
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
        ..LineCtx::default()
    }
}

/// Render `lines` into rows, each with what a click on it means.
fn render_entries<'e>(
    entries: impl Iterator<Item = &'e Entry>,
    lookup: &HashMap<MsgId, (String, String)>,
    app: &App,
    width: usize,
    no_quote: bool,
    reply_btn: bool,
) -> Vec<(Line<'static>, RowHit)> {
    let mut out = Vec::new();
    for e in entries {
        if e.raw {
            out.push((Line::styled(e.line.text.clone(), Style::default().fg(ACCENT)), RowHit::default()));
            continue;
        }
        let parent = e.line.reply_to.and_then(|p| lookup.get(&p)).map(|(n, t)| (n.as_str(), t.as_str()));
        let failed = match &e.line.state {
            LineState::Failed(why) => Some(why.as_str()),
            _ => None,
        };
        let ctx = LineCtx {
            pending: e.line.state == LineState::Pending,
            failed,
            thread_new: e.line.id.is_some_and(|id| app.thread_new.contains(&id)),
            reply_btn,
            ..line_ctx(app, parent, e.error, no_quote)
        };
        let hit = RowHit {
            id: e.line.id,
            nick: (e.line.from.is_some()).then(|| e.line.nick.clone()),
            buffer: Some(e.line.buffer.clone()),
            thread_root: e.line.id.filter(|_| e.line.reply_count > 0),
        };
        let selected = e.line.id.is_some() && e.line.id == app.sel;
        for mut l in format::format_line(&e.line, &ctx, width) {
            if selected {
                for sp in l.spans.iter_mut() {
                    sp.style = sp.style.bg(SEL_BG);
                }
            }
            out.push((l, hit.clone()));
        }
    }
    out
}

fn lookup_of<'a>(lines: impl Iterator<Item = &'a ChatLine>) -> HashMap<MsgId, (String, String)> {
    lines.filter_map(|l| l.id.map(|id| (id, (l.nick.clone(), l.text.clone())))).collect()
}

fn dim_rule(text: &str, width: usize) -> Line<'static> {
    Line::styled(format!("{text:─<width$}"), Style::default().fg(Color::DarkGray))
}

/// Bottom-anchored window of `rows` (scrolled `scroll` rows up), with a "more below" bar.
fn window(rows: Vec<(Line<'static>, RowHit)>, height: usize, scroll: usize, top_down: bool) -> (Vec<(Line<'static>, RowHit)>, usize, bool) {
    let max_scroll = rows.len().saturating_sub(height);
    let scroll = scroll.min(max_scroll);
    let end = rows.len() - scroll;
    let start = end.saturating_sub(height);
    let mut visible: Vec<(Line<'static>, RowHit)> = rows[start..end].to_vec();
    if visible.len() < height && !top_down {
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
    (visible, scroll, start == 0)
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
            let h = RowHit { id: l.id, nick: None, buffer: Some(l.buffer.clone()), thread_root: None };
            rows.extend(format::format_line(l, &ctx, width).into_iter().map(|x| (x, h.clone())));
        }
        // Newest first reads top-down, so no bottom anchoring games: show from the top.
        rows.truncate(height);
        rows
    } else {
        let lookup = lookup_of(b.lines.iter().map(|e| &e.line));
        // Panel mode: replies live in their thread, the root shows `[N replies ▸]`.
        let shown = b.lines.iter().filter(|e| !app.hidden_reply(app.cur, &e.line));
        let mut rows = render_entries(shown, &lookup, app, width, false, true);
        if b.info.id != BufferId::Status && !b.lines.is_empty() {
            let marker = if b.exhausted { "── start of history " } else { "── PgUp for older history " };
            rows.insert(0, (dim_rule(marker, width), RowHit::default()));
        }
        rows
    };

    let searching = app.search.is_some();
    let scroll = if searching { 0 } else { b.scroll };
    let (visible, scroll, at_top) = window(rows, height, scroll, searching);
    hit.at_top = !searching && at_top;
    let ctx = LineCtx { reply_btn: !searching, ..line_ctx(app, None, false, false) };
    let time_w = ctx.time_w() as u16;
    hit.nick_cols = (area.x + time_w, area.x + time_w + app.cfg.nick_width as u16);
    (hit.id_col_x, hit.reply_col_x) = gutter_xs(&ctx, area);
    hit.chat_rows = visible.iter().map(|(_, h)| h.clone()).collect();
    let lines: Vec<Line<'static>> = visible.into_iter().map(|(l, _)| l).collect();
    f.render_widget(Paragraph::new(lines), area);
    app.bufs[app.cur].scroll = scroll;
}

/// First x of the msgid and `[reply]` gutter columns in `area`, when they're shown.
fn gutter_xs(ctx: &LineCtx<'_>, area: Rect) -> (Option<u16>, Option<u16>) {
    let (id_w, reply_w) = ctx.gutter_w(area.width as usize);
    let right = area.x + area.width;
    let reply_x = (reply_w > 0).then(|| right - format::REPLY_BTN.width() as u16);
    let id_x = (id_w > 0).then(|| right - (reply_w + format::ID_CHARS) as u16);
    (id_x, reply_x)
}

/// The open thread: its root, then every reply, with its own scroll and input focus.
fn draw_thread(f: &mut Frame, app: &mut App, area: Rect, split: bool, hit: &mut HitMap) {
    let Some(t) = app.thread.as_ref() else { return };
    let focused = app.focus == crate::app::Focus::Thread || !split;
    // Beside the channel: a left border separates the panes.
    let inner = if split {
        let block = Block::default()
            .borders(Borders::LEFT)
            .border_style(Style::default().fg(if focused { ACCENT } else { Color::DarkGray }));
        let inner = block.inner(area);
        f.render_widget(block, area);
        inner
    } else {
        area
    };
    if inner.height < 2 || inner.width < 10 {
        return;
    }
    let width = inner.width as usize;
    let n = t.lines.len().saturating_sub(1);
    let s = if n == 1 { "reply" } else { "replies" };
    let hint = if !split {
        "Esc closes".to_string()
    } else if focused {
        "typing here · Tab ⇄ · Esc".to_string()
    } else {
        "Tab to type here · Esc".to_string()
    };
    let head_st = if focused {
        Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White).bg(BAR_BG)
    };
    let head = format::truncate(&format!(" thread · {n} {s} · {hint}"), width);
    let pad = width.saturating_sub(head.width());
    f.render_widget(
        Paragraph::new(format!("{head}{}", " ".repeat(pad))).style(head_st),
        Rect { height: 1, ..inner },
    );
    let body = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };

    let entries: Vec<Entry> = t.lines.iter().map(|l| Entry::backend(l.clone())).collect();
    let lookup = lookup_of(t.lines.iter());
    let mut rows = render_entries(entries[..1.min(entries.len())].iter(), &lookup, app, width, true, false);
    rows.push((dim_rule("── replies ", width), RowHit::default()));
    if entries.len() > 1 {
        rows.extend(render_entries(entries[1..].iter(), &lookup, app, width, true, false));
    } else {
        rows.push((
            Line::styled("   no replies yet: type to start the thread", Style::default().fg(Color::DarkGray)),
            RowHit::default(),
        ));
    }
    let scroll = t.scroll;
    let (visible, scroll, _) = window(rows, body.height as usize, scroll, false);
    let ctx = line_ctx(app, None, false, false);
    let time_w = ctx.time_w() as u16;
    hit.thread = Some(PaneHit {
        area: body,
        rows: visible.iter().map(|(_, h)| h.clone()).collect(),
        id_col_x: gutter_xs(&ctx, body).0,
        nick_cols: (body.x + time_w, body.x + time_w + app.cfg.nick_width as u16),
    });
    let lines: Vec<Line<'static>> = visible.into_iter().map(|(l, _)| l).collect();
    f.render_widget(Paragraph::new(lines), body);
    if let Some(t) = app.thread.as_mut() {
        t.scroll = scroll;
    }
}

fn draw_nicklist(f: &mut Frame, app: &App, area: Rect) {
    let inner_w = area.width.saturating_sub(1) as usize;
    let ops = app.nicklist.iter().filter(|m| m.op).count();
    let mut lines = vec![Line::styled(
        format::truncate(&format!("{} users, {ops} ops", app.nicklist.len()), inner_w),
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

fn draw_status(f: &mut Frame, app: &App, area: Rect, hit: &mut HitMap) {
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
    // Clickable member count: opens the member panel (F3 / /names do too).
    if b.info.id != BufferId::Status && !app.nicklist.is_empty() {
        let n = app.nicklist.len();
        let s = if n == 1 { "user" } else { "users" };
        let arrow = if app.show_nicks { "◂" } else { "▸" };
        let text = format!("[{n} {s} {arrow}]");
        let x0 = area.x + spans.iter().map(|s| s.content.width()).sum::<usize>() as u16;
        hit.users_btn = Some((area.y, x0, x0 + text.width() as u16));
        spans.push(Span::styled(text, Style::default().fg(Color::LightGreen).bg(BAR_BG).add_modifier(Modifier::UNDERLINED)));
        spans.push(Span::styled(" ", dim));
    }
    let (pending, failed) = app.undelivered();
    if failed > 0 {
        spans.push(Span::styled(
            format!("[{failed} not sent: /retry] "),
            Style::default().fg(Color::White).bg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    } else if pending > 0 && app.offline.is_empty() {
        spans.push(Span::styled(format!("[sending {pending}…] "), Style::default().fg(Color::Yellow).bg(BAR_BG)));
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

/// The command palette, floating over the top of the window.
fn draw_palette(f: &mut Frame, app: &App, area: Rect, hit: &mut HitMap) {
    let Some(p) = &app.palette else { return };
    let w = area.width.saturating_sub(4).min(72);
    if w < 24 || area.height < 8 {
        return;
    }
    let max_list = (area.height as usize).saturating_sub(6).min(14);
    let list_h = p.items.len().clamp(1, max_list.max(1));
    let r = Rect { x: area.x + (area.width - w) / 2, y: area.y + 1, width: w, height: list_h as u16 + 4 };
    f.render_widget(Clear, r);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT))
        .title(Span::styled(" jump to… ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)))
        .title_bottom(Span::styled(
            " ↑↓ move · ↩ open · esc · / commands · # channels · @ people ",
            Style::default().fg(Color::DarkGray),
        ));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let iw = inner.width as usize;

    // Query line, then a rule.
    let prompt = "› ";
    let q = format::clean(&p.query);
    let shown = if q.is_empty() {
        Line::from(vec![
            Span::styled(prompt, Style::default().fg(ACCENT)),
            Span::styled("channel, DM, person or /command", Style::default().fg(Color::DarkGray)),
        ])
    } else {
        Line::from(vec![Span::styled(prompt, Style::default().fg(ACCENT)), Span::raw(format::truncate(&q, iw.saturating_sub(3)))])
    };
    f.render_widget(Paragraph::new(shown), Rect { height: 1, ..inner });
    f.render_widget(Paragraph::new(dim_rule("", iw)), Rect { y: inner.y + 1, height: 1, ..inner });
    let cx = inner.x + (prompt.width() + q.width()).min(iw.saturating_sub(1)) as u16;
    f.set_cursor_position(Position::new(cx, inner.y));

    // Items, scrolled so the selection is visible.
    let list = Rect { y: inner.y + 2, height: list_h as u16, ..inner };
    let first = p.sel.saturating_sub(list_h - 1);
    let mut lines = Vec::new();
    if p.items.is_empty() {
        lines.push(Line::styled(format!("  nothing matches “{}”", q), Style::default().fg(Color::DarkGray)));
    }
    for (k, it) in p.items.iter().enumerate().skip(first).take(list_h) {
        let selected = k == p.sel;
        let badge = match (it.mentions, it.unread) {
            (m, _) if m > 0 => format!(" @{m} "),
            (_, u) if u > 0 => format!(" {u} "),
            _ => String::new(),
        };
        let label = format::truncate(&format::clean(&it.label), iw.saturating_sub(4 + badge.width()).min(36));
        let hint_w = iw.saturating_sub(2 + label.width() + 2 + badge.width());
        let hint = format::truncate(&format::clean(&it.hint), hint_w);
        let pad = iw.saturating_sub(2 + label.width() + 2 + hint.width() + badge.width());
        let (bg, label_st, hint_st) = if selected {
            (ACCENT, Style::default().fg(Color::Black).add_modifier(Modifier::BOLD), Style::default().fg(Color::Black))
        } else {
            (Color::Reset, Style::default().fg(Color::White).add_modifier(Modifier::BOLD), Style::default().fg(Color::DarkGray))
        };
        let badge_st = if it.mentions > 0 {
            Style::default().fg(Color::Black).bg(MENTION).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Black).bg(Color::Yellow)
        };
        let glyph_st = if selected { hint_st } else { Style::default().fg(Color::DarkGray) };
        let spans = vec![
            Span::styled(format!("{} ", it.glyph), glyph_st.bg(bg)),
            Span::styled(label, label_st.bg(bg)),
            Span::styled("  ", hint_st.bg(bg)),
            Span::styled(hint, hint_st.bg(bg)),
            Span::styled(" ".repeat(pad), hint_st.bg(bg)),
            Span::styled(badge, badge_st),
        ];
        lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(lines), list);
    hit.palette = Some((list, first));
}

fn draw_input(f: &mut Frame, app: &App, area: Rect) {
    let nick = app
        .my_nick(app.current().info.id.network())
        .map(str::to_string)
        .unwrap_or_else(|| "rainshadow".into());
    // Say where Enter goes when a thread is open.
    let prompt = if app.thread_focused() { format!("[{nick} → thread] ") } else { format!("[{nick}] ") };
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
        assert!(find(&s, "⣾⣿⣿⣿⣿⣿⣿⡄"), "banner moon row: {}", s.join("\n"));
        assert!(find(&s, " 1. status"));
        assert!(find(&s, "corvidae"));
        assert!(find(&s, "  #nest~n7edv4"));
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
        // no member column until asked for; the status bar offers it
        assert!(!find(&s, "@muninn"), "{all}");
        assert!(find(&s, "[5 users ▸]"), "{all}");
        // thread marker on the root; its replies live in the thread panel
        assert!(find(&s, "[2\u{a0}replies\u{a0}▸]"), "{all}");
        assert!(!find(&s, "↳ muninn: has anyone seen"), "{all}");
        assert!(!find(&s, "quoth the server"), "{all}");
        assert!(find(&s, "* │ lenore caws approvingly"), "{all}");
        assert!(find(&s, "--> │ huginn joined #general"), "{all}");
        assert!(find(&s, "start of history"), "{all}");
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        assert!(find(&s, &format!(" {}", &root.to_hex()[..6])), "{all}");
        // status bar and prompt
        assert!(find(&s, "[@huginn on corvidae]"), "{all}");
        assert!(s[29].starts_with("[huginn] "), "{all}");
        // the mention was cleared by viewing it
        assert!(find(&s, "  #general  ") || find(&s, "  #general │"), "{all}");

        // /set threads inline: replies come back inline under a quote
        app.submit("/set threads inline").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "↳ muninn: has anyone seen"), "{all}");
        assert!(find(&s, "quoth the server: 409"), "{all}");
        // (wide glyphs occupy two cells in the test buffer)
        assert!(find(&s, "[🪶") && find(&s, "\u{a0}2]"), "{all}");
    }

    #[tokio::test]
    async fn member_panel_toggles() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "users, 2 ops"), "{}", s.join("\n"));
        // F3 opens it
        app.on_key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "5 users, 2 ops"), "{all}");
        assert!(find(&s, "@huginn") && find(&s, "@muninn") && find(&s, " corvus"), "{all}");
        assert!(find(&s, "[5 users ◂]"), "{all}");
        // Esc closes it
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "@muninn"), "{}", s.join("\n"));
        // clicking the [N users] indicator opens it
        let y = row_of(&s, "[5 users ▸]").unwrap();
        let x = s[y as usize].find("[5 users").unwrap();
        click(&mut app, s[y as usize][..x].chars().count() as u16 + 2, y);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "@muninn"), "{}", s.join("\n"));
        // clicking a member with an empty input starts a query command
        let ny = row_of(&s, " corvus").unwrap();
        let nx = s[ny as usize].find(" corvus").unwrap();
        click(&mut app, s[ny as usize][..nx].chars().count() as u16 + 2, ny);
        assert_eq!(app.input, "/query corvus");
        // ... and with text typed, inserts the nick
        app.input = "hi".into();
        app.cursor = 2;
        click(&mut app, s[ny as usize][..nx].chars().count() as u16 + 2, ny);
        assert_eq!(app.input, "hi corvus ");
        // /names lists them and opens the panel; a narrow terminal floats it over the chat
        app.show_nicks = false;
        app.submit("/names").await;
        assert!(app.show_nicks);
        let mut narrow = Terminal::new(TestBackend::new(70, 20)).unwrap();
        let s = render(&mut app, &mut narrow).await;
        assert!(find(&s, "@huginn"), "{}", s.join("\n"));
        assert!(app.current().lines.iter().any(|e| e.line.text.starts_with("5 members: [@huginn] [@muninn]")));
    }

    #[tokio::test]
    async fn attach_and_save_files() {
        let (mut app, mut term, mut rx, _fake) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("field notes.txt");
        std::fs::write(&src, b"crows count").unwrap();
        let mut jobs = app.jobs_rx.take().unwrap();

        app.submit(&format!("/attach \"{}\" the notes", src.display())).await;
        let r = jobs.recv().await.unwrap();
        app.on_job(r);
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "sending field notes.txt (11 B)…"), "{all}");
        // (📎 is two cells wide; the scraped screen pads it with a blank cell.)
        assert!(find(&s, "huginn │ 📎"), "{all}");
        assert!(find(&s, "field notes.txt · 11 B  /save "), "{all}");
        assert!(find(&s, "the notes"), "{all}");

        let id = app.current().lines.iter().rev().find_map(|e| e.line.file.as_ref().and(e.line.id)).unwrap();
        let out = tempfile::tempdir().unwrap();
        app.submit(&format!("/save {} {}", &id.to_hex()[..6], out.path().display())).await;
        let r = jobs.recv().await.unwrap();
        assert!(r.as_ref().is_ok_and(|t| t.contains("field notes.txt")), "{r:?}");
        assert_eq!(std::fs::read(out.path().join("field notes.txt")).unwrap(), b"crows count");

        app.submit("/attach /no/such/file.png").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "/no/such/file.png: "), "{}", s.join("\n"));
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

        // reply by msgid prefix: it goes to the thread, the root's count goes up
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        let p = &root.to_hex()[..6];
        app.submit(&format!("/reply {p} checking now")).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[3\u{a0}replies\u{a0}▸]"), "{}", s.join("\n"));
        assert!(!find(&s, "checking now"), "replies stay in the thread: {}", s.join("\n"));
        app.submit(&format!("/thread {p}")).await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // wide terminal: the thread sits beside the channel, with the input on it
        assert!(find(&s, "thread · 3 replies · typing here"), "{all}");
        assert!(find(&s, "── replies"), "{all}");
        assert!(find(&s, "checking now"), "{all}");
        assert!(find(&s, "[huginn → thread] "), "{all}");
        // typing in a thread replies to its root
        app.submit("in thread").await;
        app.drain(&mut rx);
        assert_eq!(app.thread.as_ref().unwrap().lines.len(), 5);
        // Tab (nothing to complete) gives the input back to the channel
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[huginn] "), "{}", s.join("\n"));
        app.submit("back in the channel").await;
        app.drain(&mut rx);
        assert_eq!(app.thread.as_ref().unwrap().lines.len(), 5);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "huginn │ back in the channel"), "{}", s.join("\n"));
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
    async fn thread_panel_opens_by_click_and_enter() {
        let (mut app, mut term, mut rx, fake) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        // click the [N replies ▸] marker
        let y = row_of(&s, "[2\u{a0}replies\u{a0}▸]").unwrap();
        let x = s[y as usize].find("[2\u{a0}replies").unwrap();
        click(&mut app, s[y as usize][..x].chars().count() as u16 + 1, y);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(app.thread.is_some(), "{all}");
        assert!(find(&s, "thread · 2 replies"), "{all}");
        assert!(find(&s, "quoth the server: 409"), "{all}");
        // a new reply lands in the open thread, not as "new"
        let root = app.thread.as_ref().unwrap().root;
        let gid = app.current_id();
        fake.inject_reply(&gid, "corvus", "one more thing", root);
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "one more thing"), "{}", s.join("\n"));
        assert!(!app.thread_new.contains(&root));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        // with the thread closed, a new reply marks the root "new" and bumps the count
        fake.inject_reply(&gid, "poe", "and another", root);
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[4\u{a0}replies\u{a0}▸\u{a0}new]"), "{}", s.join("\n"));
        // keyboard: Alt-↑ selects messages, Enter opens the selected one's thread
        for _ in 0..3 {
            app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        }
        assert_eq!(app.sel, Some(root));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "thread · 4 replies"), "{}", s.join("\n"));
        assert!(!app.thread_new.contains(&root), "opening it clears 'new'");
        // a narrow terminal gives the thread the whole chat area
        let mut narrow = Terminal::new(TestBackend::new(90, 24)).unwrap();
        let s = render(&mut app, &mut narrow).await;
        let all = s.join("\n");
        assert!(s[0].contains("thread in #general"), "{all}");
        assert!(!find(&s, "lenore caws"), "{all}");
        assert!(find(&s, "[huginn → thread] "), "{all}");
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

    /// Channels are groups, not names (SPEC §8.2a): a second closed #nest, an open #nest
    /// next to them, and typed names resolved by tag.
    #[tokio::test]
    async fn same_name_channels_by_tag() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/join #nest closed").await;
        app.drain(&mut rx);
        app.sync().await;
        let second = app.current().info.title.clone();
        assert!(second.starts_with("#nest~") && second != "#nest~n7edv4", "{second}");
        app.submit("/msg #nest hi").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "could be any of"), "{}", s.join("\n"));
        app.submit("/msg #nest~n7edv4 tagged hello").await;
        app.drain(&mut rx);
        // A bare /join is the open channel, even while in closed ones of that name.
        app.submit("/join #nest").await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "#nest");
        app.submit("/join #NEST~N7EDV4").await;
        app.drain(&mut rx);
        assert_eq!(app.current().info.title, "#nest~n7edv4");
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "tagged hello"), "{}", s.join("\n"));
        app.submit("/join #nest~zzz").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "at least 6 characters"), "{}", s.join("\n"));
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
        // click a nick in the chat inserts it
        app.input.clear();
        app.cursor = 0;
        let ny = row_of(&s, "corvus │ mailboxes").unwrap();
        let nx = s[ny as usize].find("corvus").unwrap();
        click(&mut app, s[ny as usize][..nx].chars().count() as u16 + 1, ny);
        assert_eq!(app.input, "corvus: ");
        // click [reply] (right-hand gutter) on a message with no replies: its thread opens,
        // empty, with the input on it
        app.input.clear();
        app.cursor = 0;
        let mid = app.current().lines.iter().find(|e| e.line.text.starts_with("mailboxes")).unwrap().line.id.unwrap();
        assert!(s[ny as usize].trim_end().ends_with("[reply]"), "{}", s[ny as usize]);
        click(&mut app, term.size().unwrap().width - 3, ny);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert_eq!(app.thread.as_ref().map(|t| t.root), Some(mid), "{all}");
        assert!(find(&s, "no replies yet"), "{all}");
        assert!(find(&s, "[huginn → thread] "), "{all}");
    }

    #[tokio::test]
    async fn rename_mode_and_group_a_channel() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/group").await;
        app.submit("/group flock").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "#general isn't in a group"), "{all}");
        assert!(find(&s, "huginn filed #general under flock"), "{all}");
        // The header sits right above the grouped channel, after the ungrouped ones.
        let h = row_of(&s, "     flock").expect("group header");
        assert!(s[h as usize + 1].contains("#general"), "{all}");
        assert!(row_of(&s, "#nest~n7edv4").unwrap() < h, "{all}");

        app.submit("/rename Lobby").await;
        app.drain(&mut rx);
        assert_eq!(app.current().info.title, "#lobby", "the renamed buffer stays current");
        assert!(app.bufs.iter().all(|b| b.info.title != "#general"));
        app.submit("/mode invite").await;
        app.drain(&mut rx);
        app.submit("/mode").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "huginn renamed #general to #lobby"), "{all}");
        assert!(find(&s, "has anyone seen a stale join slot"), "history came along: {all}");
        assert!(find(&s, "#lobby (invite)"), "{all}");
        assert!(find(&s, "#lobby is invite-only"), "{all}");

        app.submit("/ungroup").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(row_of(&s, "     flock").is_none(), "{}", s.join("\n"));

        // Closed channels can't be managed.
        app.switch_to(pos(&app, "#nest~n7edv4"));
        app.submit("/rename #den").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "#nest~n7edv4 is closed (not listed)"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn list_kick_leave_pending_invites() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/list").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "channels on corvidae (4):"), "{all}");
        assert!(find(&s, "    channel       kind   users  topic"), "{all}");
        assert!(find(&s, "* #nest~n7edv4  closed     2  ops only"), "{all}");
        assert!(find(&s, "* #general      open       5"), "{all}");
        assert!(find(&s, "  #roost        invite     -  [flock] fledglings"), "{all}");
        app.submit("/join #roost").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "#roost is invite-only: ask someone in it to /invite you"), "{}", s.join("\n"));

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
        assert!(find(&s, "→ 1. get a link:"), "{all}");
        assert!(find(&s, "/network create <creation link> <name> [nick]"), "{all}");
        app.submit("/server add http://127.0.0.1:7878 tok").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "servers aren't added by hand anymore"), "{}", s.join("\n"));
        app.submit("/network create ravenmoot alice").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "no creation link on the clipboard"), "{}", s.join("\n"));
        app.submit("/network create rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=used ravenmoot alice").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "refused the creation ticket"), "{}", s.join("\n"));
        assert!(app.nets.is_empty());
        app.submit("/network create rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=Tk9a ravenmoot alice").await;
        app.drain(&mut rx);
        let _ = render(&mut app, &mut term).await;
        assert_eq!(app.current().info.title, "ravenmoot");
        assert_eq!(app.nets[0].my_nick, "alice");
        app.submit("/server list").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "server http://127.0.0.1:7878"), "the link named the server: {}", s.join("\n"));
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
    async fn network_kick_cascades() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "corvidae"));
        app.submit("/network kick huginn").await;
        app.submit("/network kick muninn too loud").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "use /network leave to leave"), "{all}");
        assert!(find(&s, "muninn was removed from corvidae by huginn"), "{all}");
        assert!(find(&s, "removed muninn: too loud"), "{all}");
        assert!(!app.bufs.iter().any(|b| b.info.title == "muninn"), "their query is dropped");
        app.switch_to(pos(&app, "#general"));
        let _ = render(&mut app, &mut term).await;
        assert!(!app.nicklist.iter().any(|m| m.nick == "muninn"), "cascaded out of #general");
        // Ops only.
        app.switch_to(pos(&app, "night-watch"));
        app.submit("/network kick sentinel").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "only ops can remove someone from the network"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn dev_mode_title_bar_dump_and_persistence() {
        let dir = std::env::temp_dir().join(format!("rainshadow-tui-dev-{}", std::process::id()));
        let store = Store::new(Some(dir.clone()));
        let (mut app, mut term, mut rx, _f) = setup_with(FakeBackend::new(T0, false), store.clone()).await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/dev").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "dev mode is off; /dev on"), "{}", s.join("\n"));
        assert!(!s[0].contains("gid:"), "{}", s[0]);

        app.submit("/dev on").await;
        let s = render(&mut app, &mut term).await;
        // #general's group ID is 0x47 × 16; 5 members → epoch 7 in the fake.
        assert!(s[0].starts_with(" #general [gid:47474747 e:7]: Nevermore"), "{}", s.join("\n"));
        app.switch_to(pos(&app, "corvidae"));
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("corvidae [gid:") && s[0].contains(" e:9 g:1]"), "{}", s[0]);

        // Bare /dev prints the network; remote strings are sanitized.
        app.submit("/nick hug\u{202e}inn").await;
        app.drain(&mut rx);
        app.submit("/dev").await;
        let texts: Vec<String> =
            app.current().lines.iter().skip_while(|e| e.line.text != "dev: corvidae").map(|e| e.line.text.clone()).collect();
        let has = |needle: &str| texts.iter().any(|t| t.contains(needle));
        for needle in [
            "dev: corvidae",
            "generation   1  epoch 9",
            "registered",
            "welcome      ",
            "    previous   ",
            "kp store     ",
            "invites (1):",
            "c0ffee4b1d2a3e5f  mailbox",
            "members (5):",
            "(me)",
            "#nest~n7edv4  closed channel  gid 00000000000000000000000000000000  epoch 4  2 members",
            "join slot",
            "muninn  query  gid",
            "server says  write key valid",
        ] {
            assert!(has(needle), "{needle:?} in {texts:#?}");
        }
        assert!(has("@huginn ") && !texts.iter().any(|t| t.contains('\u{202e}')), "{texts:#?}");

        // The setting is saved in tui.conf.
        drop(app);
        let (mut app2, mut term2, _r, _f2) = setup_with(FakeBackend::new(T0, false), store).await;
        assert!(app2.cfg.dev);
        app2.switch_to(pos(&app2, "#general"));
        let s = render(&mut app2, &mut term2).await;
        assert!(s[0].contains("[gid:47474747 e:7]"), "{}", s[0]);
        app2.submit("/dev off").await;
        let s = render(&mut app2, &mut term2).await;
        assert!(!s[0].contains("gid:"), "{}", s[0]);
        assert!(!app2.cfg.dev);
        let _ = std::fs::remove_dir_all(dir);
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
        let url = "http://127.0.0.1:7878".to_string();
        app.on_event(rainshadow_core::Event::Connectivity { server_url: url.clone(), online: false, since_ms: 1, queued: 3 });
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // full-width banner above the title bar
        assert!(s[0].starts_with(" ⚠ offline: 127.0.0.1:7878 · retrying… · 3 messages queued"), "{all}");
        assert!(s[1].contains("rainshadow v"), "{all}");
        // the legacy event for the same server doesn't add a second line
        app.on_event(rainshadow_core::Event::ServerStatus { url: url.clone(), reachable: false, last_ok_ms: None });
        let lost = app.bufs[0].lines.iter().filter(|e| e.line.text.starts_with("lost 127.0.0.1")).count();
        assert_eq!(lost, 1);
        app.on_event(rainshadow_core::Event::Connectivity { server_url: url.clone(), online: true, since_ms: 2, queued: 3 });
        let s = render(&mut app, &mut term).await;
        assert!(s[0].starts_with(" ✓ back online: 127.0.0.1:7878 · sending 3 queued messages"), "{}", s.join("\n"));
        assert!(find(&s, "is reachable again"));
        // the flash goes away by itself
        app.online_flash = Some((1, "old".into()));
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("rainshadow v"), "{}", s.join("\n"));
        // NetworkUpdated renames the network buffer
        let mut info = app.nets.iter().find(|n| n.name == "night-watch").unwrap().clone();
        info.name = "night-shift".into();
        app.on_event(rainshadow_core::Event::NetworkUpdated(info));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "night-shift"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn offline_queues_and_flushes() {
        let (mut app, mut term, mut rx, f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/fake offline").await;
        app.drain(&mut rx);
        app.submit("anyone there?").await;
        app.submit("/me waits").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(s[0].contains("⚠ offline: 127.0.0.1:7878 · retrying… · 2 messages queued"), "{all}");
        assert!(find(&s, "huginn │ ⏳  anyone there?  (queued)"), "{all}");
        assert!(find(&s, "⏳  huginn waits  (queued)"), "{all}");
        // commands that need the server say so once, plainly
        app.submit("/join #elsewhere").await;
        app.submit("/join #elsewhere").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "127.0.0.1:7878 is offline; /join needs the server"), "{all}");
        assert_eq!(app.current().lines.iter().filter(|e| e.line.text.contains("/join needs the server")).count(), 1);
        assert!(!find(&s, "transport:"), "{all}");
        // the server refuses one for good: it shows as failed, with what to do
        let q = app.current().lines.iter().find(|e| e.line.text == "waits").unwrap().line.id.unwrap();
        f.fail_pending(q, "kicked");
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "✗ huginn waits  (not sent: kicked · /retry or /discard)"), "{all}");
        assert!(find(&s, "[1 not sent: /retry]"), "{all}");
        // back online: banner flips, queued line is sent
        app.submit("/fake online").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(s[0].contains("✓ back online: 127.0.0.1:7878"), "{all}");
        assert!(find(&s, "huginn │ anyone there?"), "{all}");
        assert!(!find(&s, "⏳"), "{all}");
        // /retry puts the failed one back in the outbox: same message, now sent
        app.submit("/retry").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "sending 1 failed message(s) again"), "{all}");
        assert!(find(&s, "* │ huginn waits"), "{all}");
        assert!(!find(&s, "not sent"), "{all}");
        assert_eq!(app.current().lines.iter().filter(|e| e.line.text == "waits").count(), 1);
        assert!(app.current().lines.iter().any(|e| e.line.id == Some(q)), "retry keeps the message id");
        // /discard drops a failed message for good
        app.submit("/fake offline").await;
        app.submit("doomed").await;
        app.drain(&mut rx);
        let d = app.current().lines.iter().find(|e| e.line.text == "doomed").unwrap().line.id.unwrap();
        f.fail_pending(d, "kicked");
        app.drain(&mut rx);
        app.submit(&format!("/discard {}", &d.to_hex()[..6])).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "doomed"), "{}", s.join("\n"));
        app.submit("/fake online").await;
        app.drain(&mut rx);
        // /discard all drops queued ones too
        app.submit("/fake offline").await;
        app.submit("lost to the void").await;
        app.drain(&mut rx);
        app.submit("/discard all").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "lost to the void"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn offline_at_launch_shows_banner_immediately() {
        let fake = FakeBackend::new(T0, false);
        crate::backend::Backend::simulate_offline(&fake, true);
        let (mut app, mut term, _rx, _f) = setup_with(fake, Store::new(None)).await;
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("⚠ offline: 127.0.0.1:7878"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn palette_jumps_starts_dms_and_runs_commands() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        // Ctrl-K with the cursor at the end opens it; nothing typed lists what has activity first
        app.on_key(ctrl('k'));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, " jump to… "), "{all}");
        assert!(find(&s, "channel, DM, person or /command"), "{all}");
        assert_eq!(app.palette.as_ref().unwrap().items[0].label, "#general", "{all}");
        // type to narrow, Enter to go
        for c in "lor".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        render(&mut app, &mut term).await; // loads members and the directory
        // #lore isn't joined yet: choosing it joins it
        assert_eq!(app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).as_deref(), Some("/join #lore"));
        assert!(app.palette.is_none());
        app.submit("/join #lore").await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "#lore");
        // now it's a buffer: choosing it just switches
        app.switch_to(0);
        app.on_key(ctrl('k'));
        for c in "lor".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert!(app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).is_none());
        assert_eq!(app.current().info.title, "#lore");

        // @ lists people: one without a DM yet runs /query on their network
        app.on_key(ctrl('g'));
        for c in "@corv".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        render(&mut app, &mut term).await; // loads the members
        let line = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
        assert_eq!(line, "/query corvus");
        app.submit(&line).await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "corvus");

        // commands: arguments go to the input line, no-argument ones run
        app.on_key(ctrl('k'));
        for c in "/join".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert!(app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).is_none());
        assert_eq!(app.input, "/join ");
        // ... and Ctrl-K mid-line still kills to the end
        app.cursor = 2;
        app.on_key(ctrl('k'));
        assert!(app.palette.is_none());
        assert_eq!(app.input, "/j");
        app.input.clear();
        app.cursor = 0;
        app.on_key(ctrl('k'));
        for c in "/ids".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).as_deref(), Some("/ids"));
        // Esc closes, Backspace on an empty query too
        app.on_key(ctrl('k'));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.palette.is_none());
        app.on_key(ctrl('k'));
        app.on_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert!(app.palette.is_none());

        // click an item
        app.on_key(ctrl('k'));
        let s = render(&mut app, &mut term).await;
        let y = s.iter().position(|l| l.contains("# #general  corvidae")).unwrap_or_else(|| panic!("{}", s.join("\n"))) as u16;
        click(&mut app, 40, y);
        assert!(app.palette.is_none());
        assert_eq!(app.current().info.title, "#general");
    }

    #[tokio::test]
    async fn dms_are_listed_apart_from_channels() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        let div = row_of(&s, "direct messages").unwrap_or_else(|| panic!("{all}"));
        let dm = row_of(&s, "  muninn").unwrap();
        assert!(row_of(&s, "  #nest").unwrap() < div && div + 1 == dm, "{all}");
        // the divider isn't a buffer; the row below it still is
        click(&mut app, 3, div);
        assert_eq!(app.cur, 0);
        click(&mut app, 3, dm);
        assert_eq!(app.current().info.title, "muninn");
    }

    /// `cargo test -p rainshadow-tui dump -- --ignored --nocapture` prints the screens.
    #[tokio::test]
    #[ignore]
    async fn dump() {
        let (mut app, mut term, mut _rx, _f) = setup().await;
        println!("{}", render(&mut app, &mut term).await.join("\n"));
        app.switch_to(pos(&app, "#general"));
        println!("{}", render(&mut app, &mut term).await.join("\n"));
        app.submit("/list").await;
        println!("{}", render(&mut app, &mut term).await.join("\n"));
        app.submit("**markdown**: _works_ `here`, see [docs](https://ex.org)\n- one\n- two\n> quoted\n```\ncargo test\n```").await;
        app.drain(&mut _rx);
        println!("{}", render(&mut app, &mut term).await.join("\n"));
        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        app.on_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        println!("{}", render(&mut app, &mut term).await.join("\n"));
    }
}
