//! Weechat-style layout:
//!
//! ```text
//! ┌ rain over jpod … (only after a server has been out of reach for a while) ┐
//! ┌ title / topic ────────────────────────────────────────────────────────────┐
//! │ buffers  │ chat                          │ thread (when open)  │ members* │
//! ├ status bar  [sealed → …] [N users ▸] [for you: …] ───────────────────────┤
//! │ receipt / select-mode line (only while typing a /command or selecting)    │
//! │ [nick@network] input    ([nick@network → thread] while the thread has it) │
//! ```
//! `*` the member panel opens with F3, `/names` or a click on `[N users ▸]`.
//! Ctrl-K floats the command palette over the top of it all.

use std::collections::HashMap;

use std::num::NonZeroU16;

use ratatui::Frame;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::{Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use rainshadow_core::{BufferId, ChatLine, Compared, LineKind, LineState, MemberChangeKind, MsgId, NotifyLevel};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, BufView, Entry, ForYouKind, HitMap, PaneHit, RowHit, RUN_MS, THREAD_SPLIT_MIN_W};
use crate::format::{self, LineCtx, nick_color};
use crate::theme;

pub const BUFLIST_W: u16 = 26;
pub const NICKLIST_W: u16 = 20;

const BAR_BG: Color = Color::Indexed(236);
const TITLE_BG: Color = Color::Indexed(24);
const SEL_BG: Color = Color::Indexed(237);
const CUR_BG: Color = Color::Indexed(238);
const RAIN_BG: Color = Color::Indexed(60);

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let banner = app.banner();
    let hint = hint_line(app, area.width as usize);
    let mut cons = vec![];
    if banner.is_some() {
        cons.push(Constraint::Length(1));
    }
    cons.extend([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)]);
    if hint.is_some() {
        cons.push(Constraint::Length(1));
    }
    cons.push(Constraint::Length(1));
    let rows = Layout::default().direction(Direction::Vertical).constraints(cons).split(area);
    let off = banner.is_some() as usize;
    if let Some(text) = &banner {
        draw_banner(f, text, rows[0]);
    }
    let (title_r, main_r, status_r) = (rows[off], rows[off + 1], rows[off + 2]);
    let input_r = rows[rows.len() - 1];
    if let Some(h) = hint {
        f.render_widget(Paragraph::new(h), rows[off + 3]);
    }

    let show_nicks = app.show_nicks && app.current().info.id != BufferId::Status;
    let nick_col = show_nicks && main_r.width > BUFLIST_W + NICKLIST_W + 40;
    let mut cols = vec![Constraint::Length(BUFLIST_W), Constraint::Min(20)];
    if nick_col {
        cols.push(Constraint::Length(NICKLIST_W));
    }
    let main = Layout::default().direction(Direction::Horizontal).constraints(cols).split(main_r);

    // The thread pane sits beside the channel on a wide terminal, else replaces it.
    let center = main[1];
    let (chat_r, thread_r, split) = if app.thread.is_some() && app.search.is_none() && app.catchup.is_none() {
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
    if app.cfg.links {
        link_paths(f.buffer_mut(), &app.saved_links());
    }
}

/// Make each on-screen occurrence of a saved file's path (as `saved …` shows it) a
/// terminal hyperlink (OSC 8) to its `file://` URL, so ⌘/Ctrl-click opens it. Ratatui has
/// no hyperlinks, so this rewrites the drawn cells: each cell of the path carries its own
/// open and close sequence, with its width forced to the glyph's (the escape bytes would
/// otherwise count as width). A cell redrawn on its own is still a complete link, so a link
/// can never bleed into other text; the shared `id` makes terminals treat the cells as one
/// link. Terminals without OSC 8 ignore it (`/set links off` if one doesn't).
fn link_paths(buf: &mut Buffer, links: &[(String, String)]) {
    let area = buf.area;
    for (text, url) in links {
        // FNV-1a of the URL: the same link keeps the same id from frame to frame.
        let n = url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        let chars: Vec<String> = text.chars().map(String::from).collect();
        if chars.is_empty() {
            continue;
        }
        for y in area.top()..area.bottom() {
            let mut x = area.left();
            while x < area.right() {
                let Some(cells) = match_cells(buf, x, y, &chars) else {
                    x += 1;
                    continue;
                };
                for &cx in &cells {
                    let cell = &mut buf[(cx, y)];
                    let sym = cell.symbol().to_string();
                    let w = NonZeroU16::new(sym.width().max(1) as u16).expect("non-zero");
                    cell.set_symbol(&format!("\x1b]8;id=rs{n:x};{url}\x1b\\{sym}\x1b]8;;\x1b\\"));
                    cell.set_diff_option(CellDiffOption::ForcedWidth(w));
                }
                x = cells.last().map_or(x, |l| l + 1);
            }
        }
    }
}

/// The cells at `(x, y)` onwards that show `chars`, one per char (wide ones skip a cell).
fn match_cells(buf: &Buffer, x: u16, y: u16, chars: &[String]) -> Option<Vec<u16>> {
    let right = buf.area.right();
    let mut cx = x;
    let mut out = Vec::with_capacity(chars.len());
    for c in chars {
        if cx >= right || buf[(cx, y)].symbol() != c {
            return None;
        }
        out.push(cx);
        cx += c.width().max(1) as u16;
    }
    Some(out)
}

/// Weather, not an alarm: rain colours, no warning sign.
fn draw_banner(f: &mut Frame, text: &str, area: Rect) {
    let t = format::truncate(&format::clean(text), area.width as usize);
    let pad = (area.width as usize).saturating_sub(t.width());
    let p = Paragraph::new(format!("{t}{}", " ".repeat(pad))).style(Style::default().bg(RAIN_BG).fg(Color::White));
    f.render_widget(p, area);
}

/// The dim line above the input: the select-mode keys while a line is selected, else the
/// command's receipt while typing a `/command`.
pub fn hint_line(app: &App, width: usize) -> Option<Line<'static>> {
    let dim = Style::default().fg(theme::muted());
    let key = Style::default().fg(theme::accent());
    if app.input.is_empty()
        && !app.thread_focused()
        && let Some(id) = app.sel
    {
        let mut spans = vec![Span::styled(format!(" {} ", &id.to_hex()[..format::ID_CHARS]), dim)];
        let file: &[(&str, &str)] = if app.sel_has_file() { &[("s", "save"), ("o", "open")] } else { &[] };
        let keys = [("r", "reply"), ("t", "thread"), ("+", "react"), ("e", "edit"), ("y", "copy id"), ("u", "unread"), ("i", "info"), ("↑↓", "move"), ("Esc", "")];
        for &(k, what) in file.iter().chain(keys.iter()) {
            spans.push(Span::styled(format!(" {k}"), key));
            if !what.is_empty() {
                spans.push(Span::styled(format!(" {what} ·"), dim));
            }
        }
        return Some(Line::from(format::truncate_spans(spans, width)));
    }
    if let Some(text) = app.receipt() {
        return Some(Line::from(format::truncate_spans(vec![Span::styled(format!(" {text}"), dim)], width)));
    }
    // A bot at work: dim, no dot, like the receipt.
    let text = app.activity_line()?;
    Some(Line::from(format::truncate_spans(vec![Span::styled(format!(" {text}"), dim.add_modifier(Modifier::ITALIC))], width)))
}

fn draw_title(f: &mut Frame, app: &App, area: Rect, split: bool) {
    if let Some(flash) = app.flash_text() {
        let text = format!(" mention · {flash}");
        let p = Paragraph::new(format::truncate(&format::clean(&text), area.width as usize))
            .style(Style::default().bg(theme::accent()).fg(Color::Black).add_modifier(Modifier::BOLD));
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
        && app.catchup.is_none()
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
    let text = if app.catchup.is_some() {
        " catch-up · what's new everywhere · Alt-A walks what's for you · /done marks read · Esc closes".to_string()
    } else if let Some(s) = &app.search {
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
            (BufferId::Status, _) => format!(" rainshadow v{} · status", rainshadow_version::VERSION),
            (_, Some(t)) if !t.is_empty() => format!(" {title}: {t}"),
            (BufferId::Query { .. }, _) => format!(" {title} · direct · end-to-end encrypted (MLS, X-Wing)"),
            _ => format!(" {title}"),
        }
    };
    let p = Paragraph::new(format::truncate(&format::clean(&text), area.width as usize))
        .style(Style::default().bg(TITLE_BG).fg(Color::White));
    f.render_widget(p, area);
}

/// `─ jpod as tahlequah @ ──` fitted to `w` columns: the name gives way first, then "as".
fn band_text(name: &str, nick: &str, op: bool, w: usize) -> String {
    let at = if op { " @" } else { "" };
    let tail = format!(" as {nick}{at}");
    let name_w = name.width();
    let full = 2 + name_w + tail.width();
    let body = if full <= w {
        format!("─ {name}{tail}")
    } else if 2 + 6.min(name_w) + tail.width() <= w {
        format!("─ {}{tail}", format::truncate(name, w - 2 - tail.width()))
    } else {
        format!("─ {}", format::truncate(name, w.saturating_sub(2)))
    };
    let pad = w.saturating_sub(body.width());
    if pad == 0 {
        body
    } else {
        format!("{body} {}", "─".repeat(pad - 1))
    }
}

fn draw_buflist(f: &mut Frame, app: &App, area: Rect, hit: &mut HitMap) {
    let inner_w = area.width.saturating_sub(1) as usize;
    let dim = Style::default().fg(theme::muted());
    // Rows: one per buffer, plus a "direct messages" divider above each network's DMs and
    // a faint header above each sidebar group.
    let mut rows: Vec<(Line<'static>, Option<usize>)> = Vec::new();
    for (i, b) in app.bufs.iter().enumerate() {
        let first_dm = matches!(b.info.id, BufferId::Query { .. })
            && !app.bufs.get(i.wrapping_sub(1)).is_some_and(|p| matches!(p.info.id, BufferId::Query { .. }));
        if first_dm {
            rows.push((Line::styled(format::truncate("     direct messages", inner_w), dim), None));
        }
        if let (BufferId::Channel { .. }, Some(g)) = (&b.info.id, &b.info.section) {
            let prev = app.bufs.get(i.wrapping_sub(1)).map(|p| crate::app::section_key(&p.info));
            if prev.as_deref() != Some(crate::app::section_key(&b.info).as_str()) {
                let text = format!("     {} ", format::clean(g));
                let pad = inner_w.saturating_sub(text.width());
                rows.push((Line::styled(format::truncate(&format!("{text}{}", "─".repeat(pad.min(6))), inner_w), dim), None));
            }
        }
        let num = Span::styled(format!("{i:>2} "), dim);
        let mut spans = match &b.info.id {
            BufferId::Network(n) => {
                // A network is a band across the list in its own colour.
                let name = format::clean(&b.info.title);
                let (nick, op) = app.net_info(*n).map(|n| (format::clean(&n.my_nick), n.i_am_op)).unwrap_or_default();
                let mut st = Style::default().fg(nick_color(&name));
                if b.for_you > 0 || b.unread > 0 {
                    st = st.add_modifier(Modifier::BOLD);
                }
                vec![num, Span::styled(band_text(&name, &nick, op, inner_w.saturating_sub(3)), st)]
            }
            _ => buffer_row(b, num, inner_w),
        };
        if i == app.cur {
            for s in spans.iter_mut() {
                s.style = s.style.bg(CUR_BG);
            }
            let used: usize = spans.iter().map(|s| s.content.width()).sum();
            spans.push(Span::styled(" ".repeat(inner_w.saturating_sub(used)), Style::default().bg(CUR_BG)));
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

/// Drawn in place of `#` for a secret channel (not listed; only members know it exists).
/// U+25D8 INVERSE BULLET, a plate with a keyhole: in CP437/WGL4, so every common terminal
/// font has it, and East Asian width "neutral", so it is one cell even in CJK locales (🔒 is
/// two cells and would push the name out of line with the `#` rows; ⚿ and ◆ are "ambiguous"
/// width, and ◆ already means status/network in the palette).
pub const SECRET_GLYPH: &str = "\u{25d8}";

/// A channel, DM or the status buffer in the list. Counts only for what's for me (in the
/// accent); other unread lines make the name bold with a dot; quiet buffers stay dim.
fn buffer_row(b: &BufView, num: Span<'static>, inner_w: usize) -> Vec<Span<'static>> {
    let dim = Style::default().fg(theme::muted());
    let indent = if b.info.id == BufferId::Status { "" } else { "  " };
    let quiet = b.info.notify == NotifyLevel::Quiet;
    let mut base = match &b.info.id {
        BufferId::Status => Style::default().fg(theme::rain()),
        // No glyph for a DM, nothing that looks like presence: the nick in its colour.
        BufferId::Query { .. } => Style::default().fg(nick_color(&b.info.title)),
        _ => Style::default().fg(Color::Gray),
    };
    let for_you = if quiet { 0 } else { b.for_you };
    let unread = b.unread > 0 || b.highlight;
    if quiet {
        base = dim;
    } else if for_you > 0 || unread {
        base = base.add_modifier(Modifier::BOLD);
        if !matches!(b.info.id, BufferId::Query { .. }) {
            base = base.fg(Color::White);
        }
    }
    // `◘offshore~n7edv4`: a secret channel has the lock glyph in place of `#` and a faint tag.
    // Invite-only: faint "invite".
    let title = format::clean(&b.info.title);
    let (name, tag) = match (&b.info.id, b.info.closed, title.find('~')) {
        (BufferId::Channel { .. }, true, Some(t)) => {
            let name = &title[..t];
            (format!("{SECRET_GLYPH}{}", name.strip_prefix('#').unwrap_or(name)), title[t..].to_string())
        }
        _ => (title.clone(), String::new()),
    };
    let extra = if b.info.invite_only && !b.info.closed { " invite" } else { "" };
    let badge = if for_you > 0 {
        format!(" {for_you}")
    } else if unread && !quiet {
        " •".to_string()
    } else {
        String::new()
    };
    let room = inner_w.saturating_sub(3 + badge.width());
    let mut spans = vec![num];
    let head = format::truncate(&format!("{indent}{name}"), room);
    let left = room.saturating_sub(head.width());
    spans.push(Span::styled(head, base));
    if left > 0 && !tag.is_empty() {
        let t = format::truncate(&tag, left);
        spans.push(Span::styled(t.clone(), dim));
        let left = left.saturating_sub(t.width());
        if left > 0 && !extra.is_empty() {
            spans.push(Span::styled(format::truncate(extra, left), dim));
        }
    } else if left > 0 && !extra.is_empty() {
        spans.push(Span::styled(format::truncate(extra, left), dim));
    }
    let badge_st = if for_you > 0 {
        Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    spans.push(Span::styled(badge, badge_st));
    spans
}

fn line_ctx<'a>(app: &'a App, parent: Option<(&'a str, &'a str)>, error: bool, no_quote: bool) -> LineCtx<'a> {
    let today_ms = app.today_ms.unwrap_or_else(|| format::day_start_ms(crate::app::now_ms(), app.tz_offset_secs));
    // Dates only once the buffer goes back before today (lines are oldest first), so a
    // day's chat keeps the narrow column.
    let old = app.current().lines.first().is_some_and(|e| e.line.ts_ms < today_ms);
    LineCtx {
        show_ids: app.show_ids,
        tz_offset_secs: app.tz_offset_secs,
        time_fmt: &app.cfg.timestamp,
        old_fmt: old.then_some(app.cfg.timestamp_old.as_str()),
        today_ms,
        nick_w: app.cfg.nick_width,
        parent,
        error,
        no_quote,
        ..LineCtx::default()
    }
}

/// Folds in a run of weather lines (joins, topic) once there are this many.
const FOLD_MIN: usize = 2;

/// Is this a weather line: a notice from the backend about joins or the topic, but not a
/// membership seam (those never fold) and not the client talking?
fn is_weather(e: &Entry) -> bool {
    !e.local && !e.error && !e.raw && e.line.kind == LineKind::Notice && e.line.change.is_none() && e.line.nick != "<--"
}

/// A seam: who joined or left, and what it means for who can read.
fn seam_rows(e: &Entry, app: &App, width: usize) -> Vec<Line<'static>> {
    let Some(c) = &e.line.change else { return vec![] };
    let ctx = line_ctx(app, None, false, true);
    let mut rows = format::format_line(&e.line, &ctx, width);
    let who = format::clean(&c.nick);
    let consequence = match c.kind {
        MemberChangeKind::Joined | MemberChangeKind::Added => {
            Some(format!("{who} sees what follows; earlier history is not shared"))
        }
        MemberChangeKind::Leaving | MemberChangeKind::Removing => {
            Some(format!("removing {who}… they can still read until that lands"))
        }
        MemberChangeKind::Left | MemberChangeKind::Removed => Some(format!("{who} can't read anything from here on")),
        MemberChangeKind::Created => None,
    };
    let count = c.can_read.map(|n| format!(" · {n} can read from here on")).unwrap_or_default();
    if let Some(first) = rows.first_mut()
        && !count.is_empty()
    {
        first.spans.push(Span::styled(count, Style::default().fg(theme::muted())));
    }
    if let Some(text) = consequence {
        let gutter = ctx.time_w() + ctx.nick_w;
        rows.push(Line::from(vec![
            Span::raw(" ".repeat(gutter)),
            Span::styled(" │ ", Style::default().fg(Color::DarkGray)),
            Span::styled(format::truncate(&text, width.saturating_sub(gutter + 3)), Style::default().fg(theme::muted()).add_modifier(Modifier::ITALIC)),
        ]));
    }
    rows
}

/// What a folded run of weather lines says: `3 changes: tahlequah joined #general · topic: …`.
fn fold_row(run: &[&Entry], app: &App, width: usize) -> Line<'static> {
    let ctx = line_ctx(app, None, false, true);
    let time = ctx.stamp(run.last().map(|e| e.line.ts_ms).unwrap_or(0));
    let parts: Vec<String> = run.iter().map(|e| format::clean(&e.line.text).replace('\n', " ")).collect();
    let text = format!("{} changes: {} · Alt-W shows them", run.len(), parts.join(" · "));
    let dim = Style::default().fg(theme::muted());
    Line::from(vec![
        Span::styled(format!("{time} "), dim),
        Span::styled(format::nick_cell("~~", ctx.nick_w), dim),
        Span::styled(" │ ", Style::default().fg(Color::DarkGray)),
        Span::styled(format::truncate(&text, width.saturating_sub(ctx.prefix_w())), dim.add_modifier(Modifier::ITALIC)),
    ])
}

/// `── 3 new since 18:20 ──` in the accent (never red).
fn divider_row(app: &App, count: usize, since_ms: Option<u64>, width: usize) -> Line<'static> {
    let since = since_ms.map(|t| format!(" since {}", format::fmt_time(t, app.tz_offset_secs, "%H:%M"))).unwrap_or_default();
    let text = format!("── {count} new{since} ");
    Line::styled(format!("{text:─<width$}"), Style::default().fg(theme::accent()))
}

/// Render `lines` into rows, each with what a click on it means. `chan` is the buffer view
/// (runs, folding, the unread divider and thread hints only apply there).
fn render_entries<'e>(
    entries: impl Iterator<Item = &'e Entry>,
    lookup: &HashMap<MsgId, (String, String)>,
    app: &App,
    width: usize,
    no_quote: bool,
    chan: Option<&BufView>,
) -> Vec<(Line<'static>, RowHit)> {
    let entries: Vec<&Entry> = entries.collect();
    let me_words = app.me_words(chan.and_then(|b| b.info.id.network()));
    let fold = chan.is_some_and(|b| !b.weather_open);
    let mut out = Vec::new();
    let mut prev: Option<&ChatLine> = None;
    let mut k = 0;
    while k < entries.len() {
        let e = entries[k];
        if let Some(d) = chan.and_then(|b| b.divider.as_ref())
            && !e.local
            && e.line.seq == d.seq
        {
            out.push((divider_row(app, d.count, d.since_ms, width), RowHit::default()));
        }
        if e.raw {
            out.push((Line::styled(e.line.text.clone(), Style::default().fg(theme::rain())), RowHit::default()));
            prev = None;
            k += 1;
            continue;
        }
        if fold && is_weather(e) {
            let mut end = k;
            while end < entries.len() && is_weather(entries[end]) {
                end += 1;
            }
            if end - k >= FOLD_MIN {
                out.push((fold_row(&entries[k..end], app, width), RowHit::default()));
                prev = None;
                k = end;
                continue;
            }
        }
        if e.line.change.is_some() {
            out.extend(seam_rows(e, app, width).into_iter().map(|l| (l, RowHit::default())));
            prev = None;
            k += 1;
            continue;
        }
        let parent = e.line.reply_to.and_then(|p| lookup.get(&p)).map(|(n, t)| (n.as_str(), t.as_str()));
        let failed = match &e.line.state {
            LineState::Failed(why) => Some(why.as_str()),
            _ => None,
        };
        let run = app.cfg.runs
            && chan.is_some()
            && e.line.kind == LineKind::Privmsg
            && e.line.reply_to.is_none()
            && prev.is_some_and(|p| {
                p.kind == LineKind::Privmsg
                    && p.from.is_some()
                    && p.from == e.line.from
                    && e.line.ts_ms.saturating_sub(p.ts_ms) < RUN_MS
                    && format::fmt_time(p.ts_ms, app.tz_offset_secs, "%Y%m%d")
                        == format::fmt_time(e.line.ts_ms, app.tz_offset_secs, "%Y%m%d")
            });
        let hint = chan.and(e.line.id).filter(|_| e.line.reply_count > 0).map(|id| app.thread_hint(id));
        let ctx = LineCtx {
            pending: e.line.state == LineState::Pending,
            failed,
            thread: hint.as_ref(),
            reply_btn: chan.is_some(),
            me_words: &me_words,
            run,
            saved: e.line.file.is_some() && e.line.id.is_some_and(|id| app.saved_copy(id).is_some()),
            ..line_ctx(app, parent, e.error, no_quote)
        };
        let hit = RowHit {
            id: e.line.id,
            nick: (e.line.from.is_some()).then(|| e.line.nick.clone()),
            buffer: Some(e.line.buffer.clone()),
            thread_root: e.line.id.filter(|_| e.line.reply_count > 0),
            file_cols: None,
        };
        let selected = e.line.id.is_some() && e.line.id == app.sel;
        for mut l in format::format_line(&e.line, &ctx, width) {
            let mut hit = hit.clone();
            if e.line.file.is_some() && e.line.id.is_some() {
                hit.file_cols = format::file_cols(&l);
            }
            if selected {
                for sp in l.spans.iter_mut() {
                    sp.style = sp.style.bg(SEL_BG);
                }
            }
            out.push((l, hit));
        }
        prev = Some(&e.line);
        k += 1;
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
                Style::default().fg(Color::Black).bg(theme::rain()),
            ),
            RowHit::default(),
        );
    }
    (visible, scroll, start == 0)
}

/// The catch-up view: per network, what's for me, then what else is new.
fn catchup_rows(app: &App, width: usize) -> Vec<(Line<'static>, RowHit)> {
    let dim = Style::default().fg(theme::muted());
    let acc = Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD);
    let mut rows: Vec<(Line<'static>, RowHit)> = Vec::new();
    let cu = app.catchup_data();
    let only = app.catchup.as_ref().is_some_and(|c| c.for_you_only);
    if cu.for_you.is_empty() && cu.buffers.is_empty() {
        rows.push((Line::styled("   nothing new anywhere. ".to_string(), dim), RowHit::default()));
    }
    // Networks in buffer-list order, then the status buffer's notices.
    let mut nets: Vec<Option<rainshadow_core::NetworkId>> = app.nets.iter().map(|n| Some(n.id)).collect();
    nets.push(None);
    for net in nets {
        let fy: Vec<_> = cu.for_you.iter().filter(|f| f.line.buffer.network() == net).collect();
        let also: Vec<_> = cu.buffers.iter().filter(|b| b.buffer.id.network() == net).collect();
        if fy.is_empty() && (also.is_empty() || only) {
            continue;
        }
        let name = net.and_then(|n| app.net_info(n)).map(|n| format::clean(&n.name)).unwrap_or_else(|| "status".into());
        let st = Style::default().fg(nick_color(&name)).add_modifier(Modifier::BOLD);
        rows.push((Line::styled(format::truncate(&format!("─ {name} {}", "─".repeat(width.saturating_sub(name.width() + 3))), width), st), RowHit::default()));
        if !fy.is_empty() {
            rows.push((Line::styled("  for you", acc), RowHit::default()));
            for f in fy {
                let title = app.title_of(&f.line.buffer);
                let why = crate::app::reason_text(&f.reason);
                let id = f.line.id.map(|i| i.to_hex()[..format::ID_CHARS].to_string()).unwrap_or_default();
                let text = rainshadow_commands::markdown::plain(&format::clean(&f.line.text)).replace('\n', " ");
                let head = match f.reason {
                    rainshadow_core::ForYouReason::Direct => format!("    {title} · direct: "),
                    _ => format!("    {title} · {why} · {}: ", format::clean(&f.line.nick)),
                };
                let line = Line::from(vec![
                    Span::styled(head.clone(), Style::default().fg(Color::White)),
                    Span::raw(format::truncate(&text, width.saturating_sub(head.width() + id.len() + 2))),
                    Span::styled(format!("  {id}"), dim),
                ]);
                let hit = RowHit { id: f.line.id, nick: None, buffer: Some(f.line.buffer.clone()), thread_root: None, file_cols: None };
                rows.push((line, hit));
            }
        }
        if !also.is_empty() && !only {
            rows.push((Line::styled("  also here", dim), RowHit::default()));
            for b in also {
                let n = b.new_lines;
                let what = if n == 0 { "notices".to_string() } else { format!("{n} new") };
                let quiet = if b.buffer.notify == NotifyLevel::Quiet { " · quiet" } else { "" };
                let text = format!("    {} · {what}{quiet}", format::clean(&b.buffer.title));
                let hit = RowHit { id: None, nick: None, buffer: Some(b.buffer.id.clone()), thread_root: None, file_cols: None };
                rows.push((Line::styled(format::truncate(&text, width), Style::default().fg(Color::Gray)), hit));
            }
        }
    }
    rows.push((Line::raw(""), RowHit::default()));
    rows.push((
        Line::styled(
            format::truncate("  /reply <id> answers from here · click a line to go there · /done [network] marks read", width),
            dim,
        ),
        RowHit::default(),
    ));
    rows.push((
        Line::styled(format::truncate("  reading here marks lines read on this machine only. Nobody is told.", width), dim),
        RowHit::default(),
    ));
    rows
}

fn draw_chat(f: &mut Frame, app: &mut App, area: Rect, hit: &mut HitMap) {
    let width = area.width as usize;
    let height = area.height as usize;
    app.chat_height = height;
    let b = app.current();

    let top_down = app.search.is_some() || app.catchup.is_some();
    let rows: Vec<(Line<'static>, RowHit)> = if app.catchup.is_some() {
        let mut rows = catchup_rows(app, width);
        rows.truncate(height);
        rows
    } else if let Some(s) = &app.search {
        let mut rows = Vec::new();
        for l in &s.results {
            let title = app.title_of(&l.buffer);
            // Results come from any day: always with their date when not today's.
            let ctx = LineCtx {
                tag: Some(&title),
                no_quote: true,
                old_fmt: Some(&app.cfg.timestamp_old),
                ..line_ctx(app, None, false, true)
            };
            let h = RowHit { id: l.id, nick: None, buffer: Some(l.buffer.clone()), thread_root: None, file_cols: None };
            rows.extend(format::format_line(l, &ctx, width).into_iter().map(|x| (x, h.clone())));
        }
        // Newest first reads top-down, so no bottom anchoring games: show from the top.
        rows.truncate(height);
        rows
    } else {
        let lookup = lookup_of(b.lines.iter().map(|e| &e.line));
        // Panel mode: replies live in their thread, the root shows the thread's sentence.
        let shown = b.lines.iter().filter(|e| !app.hidden_reply(app.cur, &e.line));
        let mut rows = render_entries(shown, &lookup, app, width, false, Some(b));
        if b.info.id != BufferId::Status && !b.lines.is_empty() {
            let marker = if b.exhausted { "▁▂▄▂▆█▅▃▄▂▁ start of history " } else { "── PgUp for older history " };
            rows.insert(0, (dim_rule(marker, width), RowHit::default()));
        }
        rows
    };

    let scroll = if top_down { 0 } else { b.scroll };
    let (visible, scroll, at_top) = window(rows, height, scroll, top_down);
    hit.at_top = !top_down && at_top;
    let ctx = LineCtx { reply_btn: !top_down, ..line_ctx(app, None, false, false) };
    let time_w = ctx.time_w() as u16;
    hit.nick_cols = (area.x + time_w, area.x + time_w + app.cfg.nick_width as u16);
    (hit.id_col_x, hit.reply_col_x) = if top_down { (None, None) } else { gutter_xs(&ctx, area) };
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
            .border_style(Style::default().fg(if focused { theme::accent() } else { Color::DarkGray }));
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
    let following = if app.thread_hint(t.root).following { " · following" } else { "" };
    let hint = if !split {
        "Esc closes".to_string()
    } else if focused {
        "typing here · Tab ⇄ · Esc".to_string()
    } else {
        "Tab to type here · Esc".to_string()
    };
    let head_st = if focused {
        Style::default().fg(Color::Black).bg(theme::accent()).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White).bg(BAR_BG)
    };
    let head = format::truncate(&format!(" thread · {n} {s}{following} · {hint}"), width);
    let pad = width.saturating_sub(head.width());
    f.render_widget(
        Paragraph::new(format!("{head}{}", " ".repeat(pad))).style(head_st),
        Rect { height: 1, ..inner },
    );
    let body = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };

    let entries: Vec<Entry> = t.lines.iter().map(|l| Entry::backend(l.clone())).collect();
    let lookup = lookup_of(t.lines.iter());
    let mut rows = render_entries(entries[..1.min(entries.len())].iter(), &lookup, app, width, true, None);
    rows.push((dim_rule("── replies stay in the thread ", width), RowHit::default()));
    if entries.len() > 1 {
        rows.extend(render_entries(entries[1..].iter(), &lookup, app, width, true, None));
    } else {
        rows.push((
            Line::styled("   no replies yet: type to start the thread", Style::default().fg(theme::muted())),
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
        Style::default().fg(theme::muted()),
    )];
    for m in &app.nicklist {
        let prefix = if m.op { "@" } else { " " };
        let nick = format::clean(&m.nick);
        let mut st = Style::default().fg(nick_color(&nick));
        if m.is_me {
            st = st.add_modifier(Modifier::BOLD);
        }
        // ✓ = I compared their fingerprint with them (on this machine); a changed key is loud.
        let (mark, mark_st) = match m.compared {
            Compared::Yes { .. } => (" ✓", Style::default().fg(theme::sage())),
            Compared::KeyChanged { .. } => (" new key!", Style::default().fg(theme::danger()).add_modifier(Modifier::BOLD)),
            Compared::Never => ("", Style::default()),
        };
        // SPEC §8.13: a bot's gateway reads the channel; say which members are bots.
        let bot = if m.bot.is_some() { " bot" } else { "" };
        let room = inner_w.saturating_sub(1 + mark.width() + bot.width());
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::default().fg(theme::sage()).add_modifier(Modifier::BOLD)),
            Span::styled(format::truncate(&nick, room.max(4)), st),
            Span::styled(bot, Style::default().fg(theme::muted())),
            Span::styled(mark, mark_st),
        ]));
    }
    let p = Paragraph::new(lines)
        .block(Block::default().borders(Borders::LEFT).border_style(Style::default().fg(Color::DarkGray)));
    f.render_widget(p, area);
}

/// `5 blackberry`, `1↳ stale join`, `6 #watch`: one for-you item in the status bar.
pub fn for_you_label(app: &App, f: &crate::app::ForYou) -> String {
    let title = format::clean(&app.bufs[f.idx].info.title);
    match &f.what {
        ForYouKind::Direct | ForYouKind::Mention => format!("{} {}", f.count, format::truncate(&title, 12)),
        ForYouKind::Thread { about, .. } => format!("{}↳ {}", f.count, format::truncate(about, 12)),
    }
}

/// Buffer numbers with ordinary activity (not for me, not quiet), for the dim tail of the hotlist.
pub fn activity(app: &App) -> Vec<usize> {
    app.bufs
        .iter()
        .enumerate()
        .filter(|(i, b)| *i != app.cur && b.unread > 0 && b.for_you == 0 && b.info.notify != NotifyLevel::Quiet)
        .map(|(i, _)| i)
        .collect()
}

fn draw_status(f: &mut Frame, app: &App, area: Rect, hit: &mut HitMap) {
    let dim = Style::default().fg(Color::Gray).bg(BAR_BG);
    let br = Style::default().fg(Color::Cyan).bg(BAR_BG);
    let b = app.current();
    let mut spans = vec![
        Span::styled("[", br),
        Span::styled(jiff::fmt::strtime::format("%H:%M", &jiff::ZonedDateTime::now()).unwrap_or_default(), dim),
        Span::styled("] ", br),
    ];
    spans.push(Span::styled("[", br));
    // Catch-up takes the chat area over whatever buffer is current: say so.
    let here = if app.catchup.is_some() { "catch-up".to_string() } else { format!("{}:{}", app.cur, format::clean(&b.info.title)) };
    spans.push(Span::styled(here, Style::default().fg(Color::White).bg(BAR_BG)));
    spans.push(Span::styled("] ", br));
    // Weather: out of reach, waiting, back.
    let (pending, failed) = app.undelivered();
    if !app.offline.is_empty() {
        let w = app.waiting_text().map(|w| format!(" · {w}")).unwrap_or_default();
        spans.push(Span::styled(format!("[offline{w}] "), Style::default().fg(theme::rain()).bg(BAR_BG).add_modifier(Modifier::BOLD)));
    } else if let Some(note) = app.online_note() {
        spans.push(Span::styled(format!("[{note}] "), Style::default().fg(theme::sage()).bg(BAR_BG)));
    } else if pending > 0 {
        spans.push(Span::styled(format!("[sending {pending}…] "), Style::default().fg(theme::rain()).bg(BAR_BG)));
    }
    if failed > 0 {
        spans.push(Span::styled(
            format!("[{failed} not sent: /retry] "),
            Style::default().fg(Color::White).bg(theme::danger()).add_modifier(Modifier::BOLD),
        ));
    }
    // The hotlist: what's for me with its reason, then plain activity as dim numbers.
    let fy = app.for_you();
    if !fy.is_empty() {
        let acc = Style::default().fg(theme::accent()).bg(BAR_BG).add_modifier(Modifier::BOLD);
        spans.push(Span::styled("[for you: ", acc));
        for (k, item) in fy.iter().enumerate() {
            if k > 0 {
                spans.push(Span::styled(", ", dim));
            }
            spans.push(Span::styled(for_you_label(app, item), Style::default().fg(theme::accent()).bg(BAR_BG)));
        }
        spans.push(Span::styled("] ", acc));
    }
    let act = activity(app);
    if !act.is_empty() {
        let nums: Vec<String> = act.iter().map(|n| n.to_string()).collect();
        spans.push(Span::styled(format!("[{}] ", nums.join(" ")), Style::default().fg(theme::muted()).bg(BAR_BG)));
    }
    // Clickable member count: opens the member panel (F3 / /names do too).
    let users = (b.info.id != BufferId::Status && !app.nicklist.is_empty()).then(|| {
        let n = app.nicklist.len();
        let s = if n == 1 { "user" } else { "users" };
        let arrow = if app.show_nicks { "◂" } else { "▸" };
        format!("[{n} {s} {arrow}]")
    });
    // (After what needs me, so a narrow terminal cuts these first.)
    // Who can read what I type here: names while they fit beside what follows, else a count.
    let after = users.as_ref().map_or(0, |u| u.width() + 1)
        + if app.thread.is_some() { "[thread] ".width() } else { 0 }
        + if app.search.is_some() { "[search] ".width() } else { 0 };
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    let room = (area.width as usize).saturating_sub(used + after + "[] ".width());
    if let Some(aud) = app.audience(room) {
        spans.push(Span::styled(format!("[{aud}] "), Style::default().fg(theme::sage()).bg(BAR_BG)));
    }
    if let Some(text) = users {
        let x0 = area.x + spans.iter().map(|s| s.content.width()).sum::<usize>() as u16;
        hit.users_btn = Some((area.y, x0, x0 + text.width() as u16));
        spans.push(Span::styled(text, Style::default().fg(Color::Gray).bg(BAR_BG).add_modifier(Modifier::UNDERLINED)));
        spans.push(Span::styled(" ", dim));
    }
    if app.thread.is_some() {
        spans.push(Span::styled("[thread] ", Style::default().fg(theme::accent()).bg(BAR_BG)));
    }
    if app.search.is_some() {
        spans.push(Span::styled("[search] ", Style::default().fg(theme::accent()).bg(BAR_BG)));
    }
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    spans.push(Span::styled(" ".repeat((area.width as usize).saturating_sub(used)), dim));
    f.render_widget(Paragraph::new(Line::from(format::truncate_spans(spans, area.width as usize))), area);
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
        .border_style(Style::default().fg(theme::accent()))
        .title(Span::styled(" jump to… ", Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD)))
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
            Span::styled(prompt, Style::default().fg(theme::accent())),
            Span::styled("channel, DM, person or /command", Style::default().fg(Color::DarkGray)),
        ])
    } else {
        Line::from(vec![Span::styled(prompt, Style::default().fg(theme::accent())), Span::raw(format::truncate(&q, iw.saturating_sub(3)))])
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
            (theme::accent(), Style::default().fg(Color::Black).add_modifier(Modifier::BOLD), Style::default().fg(Color::Black))
        } else {
            (Color::Reset, Style::default().fg(Color::White).add_modifier(Modifier::BOLD), Style::default().fg(Color::DarkGray))
        };
        let badge_st = if it.mentions > 0 {
            Style::default().fg(Color::Black).bg(theme::accent()).add_modifier(Modifier::BOLD)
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
    // `[tahlequah@jpod]`: who I am, and where.
    let net = app.current().info.id.network().and_then(|n| app.net_info(n));
    let (nick, who) = match net {
        Some(n) => (format::clean(&n.my_nick), format!("{}@{}", format::clean(&n.my_nick), format::clean(&n.name))),
        None => ("rainshadow".to_string(), "rainshadow".to_string()),
    };
    // Say where Enter goes when a thread is open.
    let prompt = if app.thread_focused() { format!("[{who} → thread] ") } else { format!("[{who}] ") };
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
                    s.push_str(&strip_links(buf[(x, y)].symbol()));
                }
                s
            })
            .collect()
    }

    /// A cell's text without the OSC 8 link around it.
    fn strip_links(sym: &str) -> String {
        let mut out = String::new();
        let mut rest = sym;
        while let Some(i) = rest.find("\x1b]8;") {
            out.push_str(&rest[..i]);
            let tail = &rest[i..];
            let end = tail.find("\x1b\\").map_or(tail.len(), |j| j + 2);
            rest = &tail[end..];
        }
        out.push_str(rest);
        out
    }

    /// The link a screen cell carries, if any.
    fn link_at(term: &Terminal<TestBackend>, x: u16, y: u16) -> Option<String> {
        let sym = term.backend().buffer()[(x, y)].symbol().to_string();
        let start = sym.find("\x1b]8;")?;
        let params = &sym[start + 4..];
        let end = params.find("\x1b\\")?;
        params[..end].split_once(';').map(|(_, url)| url.to_string())
    }

    async fn setup_with(fake: FakeBackend, store: Store) -> (App, Terminal<TestBackend>, tokio::sync::broadcast::Receiver<rainshadow_core::Event>, FakeBackend) {
        let rx = crate::backend::Backend::subscribe(&fake);
        let app = App::new(Arc::new(fake.clone()), 0, store).await;
        let term = Terminal::new(TestBackend::new(120, 30)).unwrap();
        (app, term, rx, fake)
    }

    /// The canned pod, starting in the status buffer (catch-up closed; see
    /// `catch_up_opens_at_start_when_something_is_for_you`).
    async fn setup() -> (App, Terminal<TestBackend>, tokio::sync::broadcast::Receiver<rainshadow_core::Event>, FakeBackend) {
        let (mut app, term, rx, fake) = setup_with(FakeBackend::new(T0, false), Store::new(None)).await;
        app.catchup = None;
        // The sample chat is from T0's day: that is today here.
        app.today_ms = Some(format::day_start_ms(T0, app.tz_offset_secs));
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
    async fn startup_shows_banner_and_buffers() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "r a i n s h a d o w"), "{}", s.join("\n"));
        assert!(find(&s, "⣾⣿⣿⣿⣿⣿⣿⡄"), "banner moon row: {}", s.join("\n"));
        let all = s.join("\n");
        // Numbered from 0 (status); networks are bands with who I am there.
        assert!(find(&s, " 0 status"), "{all}");
        assert!(find(&s, " 1 ─ jpod as tahlequah @"), "{all}");
        // A secret channel: the lock glyph in place of `#`, then its tag.
        assert!(find(&s, "   ◘offshore~n7edv4"), "{all}");
        assert!(find(&s, "   blackberry 2"), "{all}");
        assert!(find(&s, " 5 ─ lpod as tahlequah"), "{all}");
        assert!(find(&s, "[rainshadow] "));
        // On a network already: no first-run guide.
        assert!(!find(&s, "first steps"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn buffer_list_and_hotlist_show_unread_and_mentions() {
        let (mut app, mut term, mut _rx, _f) = setup().await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // #general: 3 unread, 2 of them for me (a mention, a reply in a thread I follow);
        // only the for-me count shows. The DM with blackberry: 2.
        assert!(find(&s, "   #general 2 "), "{all}");
        assert!(find(&s, "   blackberry 2 "), "{all}");
        // The hotlist says why: the thread is its own item, named by its root.
        assert!(find(&s, "[for you: 1 #general, 1↳ stale join, 2 blackberry]"), "{all}");
        // Plain activity is a dim number; a quiet buffer is dim, with no dot and no count.
        let w = app.bufs[pos(&app, "#watch")].info.id.clone();
        _f.inject(&w, "sentinel", "the wall is quiet");
        app.drain(&mut _rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "   #watch •"), "{}", s.join("\n"));
        assert!(find(&s, "2 blackberry] [6] "), "{}", s.join("\n"));
        app.switch_to(pos(&app, "#watch"));
        app.submit("/notify quiet").await;
        app.switch_to(0);
        _f.inject(&w, "sentinel", "still quiet");
        app.drain(&mut _rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "   #watch  "), "{all}");
        assert!(!find(&s, "[6]"), "{all}");
        // Alt-A walks what's for me, in buffer order; Alt-< goes back.
        let alt = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
        app.on_key(alt('a'));
        assert_eq!(app.current().info.title, "#general");
        app.on_key(alt('a'));
        let _ = render(&mut app, &mut term).await;
        assert!(app.thread.is_some(), "the followed thread opens");
        app.on_key(alt('a'));
        assert_eq!(app.current().info.title, "blackberry");
        app.on_key(alt('<'));
        assert_eq!(app.current().info.title, "#general");
        // ... and again walks further back, not back and forth.
        app.submit("/back").await;
        assert_eq!(app.current().info.title, "status");
        app.submit("/next").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "nothing is waiting for you"), "{}", s.join("\n"));
    }

    /// The status bar never cuts the hotlist or `[N users ▸]`: the audience gives up its
    /// names, then itself, before anything else is clipped.
    #[tokio::test]
    async fn status_bar_fits_by_width() {
        for width in [120u16, 80] {
            let (mut app, _term, _rx, _f) = setup().await;
            let mut term = Terminal::new(TestBackend::new(width, 30)).unwrap();
            app.switch_to(pos(&app, "#general"));
            let s = render(&mut app, &mut term).await;
            let bar = s[28].trim_end();
            assert!(bar.contains("[for you: 1↳ stale join, 2 blackberry]"), "{width}: {bar}");
            assert!(bar.ends_with("[5 users ▸]"), "{width}: {bar}");
            assert!(!bar.contains('…'), "{width}: {bar}");
            if width == 120 {
                assert!(bar.contains("[sealed → 5]"), "{width}: {bar}");
            }
            // Few enough names to fit: they're shown (at 80 there's no room, so none of it).
            app.switch_to(pos(&app, "#offshore~n7edv4"));
            let s = render(&mut app, &mut term).await;
            let bar = s[28].trim_end();
            let want = if width == 120 { "[sealed → blackberry +you] [2 users ▸]" } else { "2 blackberry] [2 users ▸]" };
            assert!(bar.ends_with(want), "{width}: {bar}");
        }
    }

    /// A bot's activity line sits in the hint row above the input until the core clears it;
    /// a thread one says so in the channel and shows plainly in that thread's pane.
    #[tokio::test]
    async fn a_bots_activity_shows_above_the_input() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "thinking"), "{}", s.join("\n"));
        let general = app.current_id();
        let who = app.nicklist.iter().find(|m| !m.is_me).unwrap().clone();
        let act = |text: Option<&str>, thread| {
            rainshadow_core::Event::Activity(rainshadow_core::BotActivity {
                buffer: general.clone(),
                member: who.id,
                nick: "orcabot".into(),
                text: text.map(Into::into),
                thread,
                expires_ms: 0,
            })
        };
        app.on_event(act(Some(""), None));
        let s = render(&mut app, &mut term).await;
        assert_eq!(row_of(&s, "orcabot is thinking…"), Some(28), "{}", s.join("\n"));
        app.on_event(act(Some("searching email…"), None));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, " orcabot: searching email…"), "{}", s.join("\n"));
        assert!(!find(&s, "……"));
        // Elsewhere it isn't shown.
        app.switch_to(0);
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "searching email"), "{}", s.join("\n"));
        app.switch_to(pos(&app, "#general"));
        // A clear takes it away.
        app.on_event(act(None, None));
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "orcabot"), "{}", s.join("\n"));
        // In a thread: the channel says where.
        let root = MsgId([9; 32]);
        app.on_event(act(Some("reading the thread"), Some(root)));
        assert_eq!(app.activity_line().as_deref(), Some("orcabot: reading the thread… (in a thread)"));
    }

    #[tokio::test]
    async fn channel_view_layout() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // title/topic bar
        assert!(s[0].contains("#general: Salish Sea"), "{all}");
        // no member column until asked for; the status bar offers it
        assert!(!find(&s, "@blackberry"), "{all}");
        assert!(find(&s, "[5 users ▸]"), "{all}");
        // the thread as a sentence under its root; its replies live in the thread panel
        assert!(find(&s, "│ ↳ 3 replies · ruffles, granny · 1 new · following"), "{all}");
        assert!(!find(&s, "↳ blackberry: has anyone seen"), "{all}");
        assert!(!find(&s, "the server says"), "{all}");
        assert!(find(&s, "* │ scarlet breaches approvingly"), "{all}");
        // a seam says who can read from here on, and what that means
        assert!(find(&s, "--> │ tahlequah joined #general · 5 can read from here on"), "{all}");
        assert!(find(&s, "│ tahlequah sees what follows; earlier history is not shared"), "{all}");
        // the two topic changes fold into one weather line; Alt-W shows them
        assert!(find(&s, "~~ │ 2 changes: topic: be kind (set by blackberry) · topic: Salish Sea"), "{all}");
        assert!(find(&s, "▁▂▄▂▆█▅▃▄▂▁ start of history"), "{all}");
        // where I left off, in the accent
        let div = row_of(&s, "── 3 new since ").unwrap_or_else(|| panic!("{all}"));
        assert!(s[div as usize + 1].contains("tahlequah: can you look"), "{all}");
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        assert!(find(&s, &format!(" {}", &root.to_hex()[..6])), "{all}");
        // status bar: who reads what I type, most recent speakers first; the prompt
        assert!(find(&s, "[2:#general] [for you: 1↳ stale join, 2 blackberry] [sealed → 5] [5 users ▸]"), "{all}");
        assert!(s[29].starts_with("[tahlequah@jpod] "), "{all}");
        // the mention was cleared by viewing it
        assert!(find(&s, "   #general      "), "{all}");
        app.on_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "-- │ topic: be kind (set by blackberry)"), "{}", s.join("\n"));
        // runs: a second line from the same sender leaves the nick column blank
        app.submit("/set runs on").await;
        app.submit("one").await;
        app.submit("two").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "tahlequah │ one"), "{all}");
        assert!(s.iter().any(|l| l.ends_with("│ two") || l.contains("             │ two")), "{all}");

        // /set threads inline: replies come back inline under a quote
        app.submit("/set threads inline").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "↳ blackberry: has anyone seen"), "{all}");
        assert!(find(&s, "the server says: 409"), "{all}");
        // (wide glyphs occupy two cells in the test buffer)
        assert!(find(&s, "[🌊") && find(&s, "\u{a0}2]"), "{all}");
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
        assert!(find(&s, "@tahlequah") && find(&s, "@blackberry") && find(&s, " ruffles"), "{all}");
        assert!(find(&s, "[5 users ◂]"), "{all}");
        // Esc closes it
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "@blackberry"), "{}", s.join("\n"));
        // clicking the [N users] indicator opens it
        let y = row_of(&s, "[5 users ▸]").unwrap();
        let x = s[y as usize].find("[5 users").unwrap();
        click(&mut app, s[y as usize][..x].chars().count() as u16 + 2, y);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "@blackberry"), "{}", s.join("\n"));
        // clicking a member with an empty input starts a query command
        let ny = row_of(&s, " ruffles").unwrap();
        let nx = s[ny as usize].find(" ruffles").unwrap();
        click(&mut app, s[ny as usize][..nx].chars().count() as u16 + 2, ny);
        assert_eq!(app.input, "/query ruffles");
        // ... and with text typed, inserts the nick
        app.input = "hi".into();
        app.cursor = 2;
        click(&mut app, s[ny as usize][..nx].chars().count() as u16 + 2, ny);
        assert_eq!(app.input, "hi ruffles ");
        // /names lists them and opens the panel; a narrow terminal floats it over the chat
        app.show_nicks = false;
        app.submit("/names").await;
        assert!(app.show_nicks);
        let mut narrow = Terminal::new(TestBackend::new(70, 20)).unwrap();
        let s = render(&mut app, &mut narrow).await;
        assert!(find(&s, "@tahlequah"), "{}", s.join("\n"));
        assert!(app.current().lines.iter().any(|e| e.line.text.starts_with("5 members: [@blackberry] [@tahlequah]")));
    }

    #[tokio::test]
    async fn attach_and_save_files() {
        let (mut app, mut term, mut rx, _fake) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("field notes.txt");
        std::fs::write(&src, b"orcas count").unwrap();
        let mut jobs = app.jobs_rx.take().unwrap();

        app.submit(&format!("/attach \"{}\" the notes", src.display())).await;
        let r = jobs.recv().await.unwrap();
        app.on_job(r);
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "sending field notes.txt (11 B)…"), "{all}");
        // (📎 is two cells wide; the scraped screen pads it with a blank cell.)
        assert!(find(&s, "tahlequah │ 📎"), "{all}");
        // the hint teaches the easy way (select it, s), not a command to type
        assert!(find(&s, "field notes.txt · 11 B  s save  the notes"), "{all}");
        assert!(!find(&s, "/save "), "{all}");

        let id = app.current().lines.iter().rev().find_map(|e| e.line.file.as_ref().and(e.line.id)).unwrap();
        let out = tempfile::tempdir().unwrap();
        app.submit(&format!("/save {} {}", &id.to_hex()[..6], out.path().display())).await;
        let r = jobs.recv().await.unwrap();
        assert!(r.as_ref().is_ok_and(|t| t.contains("field notes.txt")), "{r:?}");
        assert_eq!(std::fs::read(out.path().join("field notes.txt")).unwrap(), b"orcas count");
        app.on_job(r);
        // (wide enough for the temp dir's path on one row: a wrapped path isn't a link)
        let mut term = Terminal::new(TestBackend::new(240, 30)).unwrap();
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // saved: the line says so, and the path in the notice is a file:// link
        assert!(find(&s, "field notes.txt · 11 B  saved ✓  the notes"), "{all}");
        let saved = out.path().join("field notes.txt");
        let notice = format!("saved {}", crate::app::tilde(&saved));
        let y = row_of(&s, &notice).unwrap_or_else(|| panic!("{all}"));
        let x = s[y as usize][..s[y as usize].find(&notice).unwrap()].width() as u16 + "saved ".len() as u16;
        let url = crate::app::file_url(&std::path::absolute(&saved).unwrap());
        assert!(url.ends_with("/field%20notes.txt"), "{url}");
        assert_eq!(link_at(&term, x, y).as_deref(), Some(url.as_str()));
        assert_eq!(link_at(&term, x + crate::app::tilde(&saved).width() as u16 - 1, y).as_deref(), Some(url.as_str()));
        assert_eq!(link_at(&term, x - 1, y), None, "the link is the path only");
        assert_eq!(link_at(&term, x + crate::app::tilde(&saved).width() as u16, y), None);
        // /set links off: plain text
        app.submit("/set links off").await;
        render(&mut app, &mut term).await;
        assert_eq!(link_at(&term, x, y), None);

        app.submit("/attach /no/such/file.png").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "/no/such/file.png: "), "{}", s.join("\n"));
    }

    /// #general with its files, a fresh save dir and a recording opener; jobs come back on
    /// the receiver. The terminal is wide enough for a temp dir's path on one row.
    async fn files_setup() -> (
        App,
        Terminal<TestBackend>,
        tokio::sync::mpsc::UnboundedReceiver<Result<String, String>>,
        tempfile::TempDir,
        Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>,
        tokio::sync::broadcast::Receiver<rainshadow_core::Event>,
    ) {
        let (mut app, _term, rx, _f) = setup().await;
        let term = Terminal::new(TestBackend::new(240, 30)).unwrap();
        app.switch_to(pos(&app, "#general"));
        let dir = tempfile::tempdir().unwrap();
        app.save_dir = Some(dir.path().to_path_buf());
        let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
        let o = opened.clone();
        app.opener = Arc::new(move |p: &std::path::Path| {
            o.lock().unwrap().push(p.to_path_buf());
            Ok(())
        });
        let jobs = app.jobs_rx.take().unwrap();
        (app, term, jobs, dir, opened, rx)
    }

    fn file_id(app: &App, name: &str) -> MsgId {
        app.current().lines.iter().find(|e| e.line.file.as_ref().is_some_and(|f| f.name == name)).and_then(|e| e.line.id).unwrap()
    }

    /// Select mode on a file line: `s` saves it, `o` saves and opens it; the hint line says so.
    #[tokio::test]
    async fn select_mode_saves_and_opens_files() {
        let (mut app, mut term, mut jobs, dir, opened, _rx) = files_setup().await;
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        // not a file line: no s/o, and s just starts typing
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "  r reply · t thread · + react · e edit · y copy id · u unread · i info · ↑↓ move · Esc"), "{all}");
        assert!(!find(&s, "s save · o open"), "{all}");
        // up to the pdf
        let pdf = file_id(&app, "guest-wifi-quarter.pdf");
        while app.sel != Some(pdf) {
            app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        }
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        let short = &pdf.to_hex()[..6];
        assert!(find(&s, &format!(" {short}  s save · o open · r reply · t thread")), "{all}");
        assert!(find(&s, "📎  guest-wifi-quarter.pdf · 26 KB  s save  new guest wifi"), "{all}");
        let line = app.on_key(key('s')).unwrap();
        assert_eq!(line, format!("/save {short}"));
        app.submit(&line).await;
        let r = jobs.recv().await.unwrap();
        let path = dir.path().join("guest-wifi-quarter.pdf");
        assert_eq!(r, Ok(format!("saved {}", crate::app::tilde(&path))));
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));
        app.on_job(r);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "guest-wifi-quarter.pdf · 26 KB  saved ✓"), "{}", s.join("\n"));
        assert_eq!(app.sel, Some(pdf), "the selection stays");
        // o: already saved, so it opens that copy (no second one)
        let line = app.on_key(key('o')).unwrap();
        assert_eq!(line, format!("/open {short}"));
        app.submit(&line).await;
        assert_eq!(*opened.lock().unwrap(), vec![path.clone()]);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, &format!("opening {}", crate::app::tilde(&path))), "{}", s.join("\n"));
        // o on a file not saved yet: saved, then opened
        let mp3 = file_id(&app, "j-pod-calls.mp3");
        app.sel = Some(mp3);
        let line = app.on_key(key('o')).unwrap();
        app.submit(&line).await;
        let mp3_path = dir.path().join("j-pod-calls.mp3");
        assert_eq!(jobs.recv().await.unwrap(), Ok(format!("saved {}", crate::app::tilde(&mp3_path))));
        assert_eq!(jobs.recv().await.unwrap(), Ok(format!("opening {}", crate::app::tilde(&mp3_path))));
        assert_eq!(opened.lock().unwrap().last(), Some(&mp3_path));
    }

    /// `/open` never hands the OS something that could run.
    #[tokio::test]
    async fn open_refuses_runnable_files() {
        let (mut app, _term, mut jobs, dir, opened, mut rx) = files_setup().await;
        let src = tempfile::tempdir().unwrap();
        let sh = src.path().join("fix-wifi.command");
        std::fs::write(&sh, b"#!/bin/sh\necho hi\n").unwrap();
        app.submit(&format!("/attach {}", sh.display())).await;
        assert_eq!(jobs.recv().await.unwrap(), Ok(String::new()));
        app.drain(&mut rx);
        app.submit("/open").await;
        let saved = dir.path().join("fix-wifi.command");
        assert_eq!(jobs.recv().await.unwrap(), Ok(format!("saved {}", crate::app::tilde(&saved))));
        let r = jobs.recv().await.unwrap();
        assert!(r.as_ref().is_err_and(|e| e.contains("not opening that kind of file")), "{r:?}");
        assert!(opened.lock().unwrap().is_empty());
    }

    /// `/save` with no msgid: the selected line's file, else the newest file here.
    #[tokio::test]
    async fn save_without_id() {
        let (mut app, _term, mut jobs, dir, _opened, _rx) = files_setup().await;
        app.submit("/save").await;
        let mp3 = dir.path().join("j-pod-calls.mp3");
        assert_eq!(jobs.recv().await.unwrap(), Ok(format!("saved {}", crate::app::tilde(&mp3))));
        assert!(mp3.is_file());
        // again: it's already there, nothing new is written
        app.submit("/save").await;
        let s = app.current().lines.last().unwrap().line.text.clone();
        assert_eq!(s, format!("saved {} (already)", crate::app::tilde(&mp3)));
        // a selected file line wins; a path without an id is the destination
        app.sel = Some(file_id(&app, "guest-wifi-quarter.pdf"));
        let other = tempfile::tempdir().unwrap();
        app.submit(&format!("/save {}", other.path().display())).await;
        assert!(jobs.recv().await.unwrap().is_ok());
        assert!(other.path().join("guest-wifi-quarter.pdf").is_file());
        // a selected line without a file: the newest file instead
        app.sel = app.current().lines.iter().rev().find_map(|e| e.line.file.is_none().then_some(e.line.id).flatten());
        app.submit(&format!("/save {}", other.path().display())).await;
        assert!(jobs.recv().await.unwrap().is_ok());
        assert!(other.path().join("j-pod-calls.mp3").is_file());
        // nowhere to look
        app.switch_to(pos(&app, "#offshore~n7edv4"));
        app.submit("/save").await;
        let last = app.current().lines.last().unwrap();
        assert!(last.error && last.line.text.contains("no file in here to save"), "{:?}", last.line.text);
    }

    /// Clicking a file's name or its save hint saves it.
    #[tokio::test]
    async fn click_file_name_to_save() {
        let (mut app, mut term, mut jobs, dir, _opened, _rx) = files_setup().await;
        let pdf = file_id(&app, "guest-wifi-quarter.pdf");
        for needle in ["guest-wifi-quarter.pdf", "s save"] {
            let s = render(&mut app, &mut term).await;
            let y = row_of(&s, "guest-wifi-quarter.pdf").unwrap();
            let row = &s[y as usize];
            let x = row[..row.find(needle).unwrap()].width() as u16 + 1;
            click(&mut app, x, y);
            let line = app.take_queued_line().unwrap_or_else(|| panic!("{needle}: {}", s.join("\n")));
            assert_eq!(line, format!("/save {}", &pdf.to_hex()[..6]));
        }
        // the caption isn't a save button
        let s = render(&mut app, &mut term).await;
        let y = row_of(&s, "guest-wifi-quarter.pdf").unwrap();
        let row = &s[y as usize];
        click(&mut app, row[..row.find("new guest wifi").unwrap()].width() as u16 + 2, y);
        assert_eq!(app.take_queued_line(), None);
        app.submit(&format!("/save {}", &pdf.to_hex()[..6])).await;
        assert!(jobs.recv().await.unwrap().is_ok());
        assert!(dir.path().join("guest-wifi-quarter.pdf").is_file());
    }

    #[tokio::test]
    async fn send_reply_thread_and_unread() {
        let (mut app, mut term, mut rx, fake) = setup().await;
        app.switch_to(pos(&app, "#general"));

        let line = type_line(&mut app, "hello pod").unwrap();
        app.submit(&line).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "tahlequah │ hello pod"), "{}", s.join("\n"));

        // reply by msgid prefix: it goes to the thread, the root's count goes up
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        let p = &root.to_hex()[..6];
        app.submit(&format!("/reply {p} checking now")).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        // my reply doesn't mark ruffles's earlier one as seen
        assert!(find(&s, "↳ 4 replies · ruffles, granny, tahleq… · 1 new · following"), "{}", s.join("\n"));
        assert!(!find(&s, "checking now"), "replies stay in the thread: {}", s.join("\n"));
        app.submit(&format!("/thread {p}")).await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        // wide terminal: the thread sits beside the channel, with the input on it
        assert!(find(&s, "thread · 4 replies · following · typing"), "{all}");
        assert!(find(&s, "── replies stay in the thread"), "{all}");
        assert!(find(&s, "checking now"), "{all}");
        assert!(find(&s, "[tahlequah@jpod → thread] "), "{all}");
        // typing in a thread replies to its root
        app.submit("in thread").await;
        app.drain(&mut rx);
        assert_eq!(app.thread.as_ref().unwrap().lines.len(), 6);
        // Tab (nothing to complete) gives the input back to the channel
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[tahlequah@jpod] "), "{}", s.join("\n"));
        app.submit("back in the channel").await;
        app.drain(&mut rx);
        assert_eq!(app.thread.as_ref().unwrap().lines.len(), 6);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "tahlequah │ back in the channel"), "{}", s.join("\n"));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.thread.is_none());

        // my own message elsewhere isn't unread; someone else's is
        let q = pos(&app, "blackberry");
        assert_eq!(app.bufs[q].unread, 2, "two waiting from the start");
        app.submit("/msg blackberry ping").await;
        app.drain(&mut rx);
        assert_eq!(app.bufs[q].unread, 2);
        let qid = app.bufs[q].info.id.clone();
        fake.inject(&qid, "blackberry", "pong");
        app.drain(&mut rx);
        assert_eq!(app.bufs[q].unread, 3);
        // every incoming DM line is for me (core semantics)
        assert_eq!(app.bufs[q].for_you, 3);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "3 blackberry]"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn thread_panel_opens_by_click_and_enter() {
        let (mut app, mut term, mut rx, fake) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        // click the thread's sentence under its root
        let y = row_of(&s, "↳ 3 replies").unwrap();
        let x = s[y as usize].find("↳ 3 replies").unwrap();
        click(&mut app, s[y as usize][..x].chars().count() as u16 + 1, y);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(app.thread.is_some(), "{all}");
        assert!(find(&s, "thread · 3 replies · following"), "{all}");
        assert!(find(&s, "the server says:"), "{all}");
        // typing goes to the thread: no select-mode keys while it has the input
        assert!(!find(&s, "r reply · t thread"), "{all}");
        // a new reply lands in the open thread, not as "new"
        let root = app.thread.as_ref().unwrap().root;
        let gid = app.current_id();
        fake.inject_reply(&gid, "ruffles", "one more thing", root);
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "one more thing"), "{}", s.join("\n"));
        assert_eq!(app.thread_hint(root).new, 0);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        // with the thread closed, a new reply in this followed thread says "1 new"
        fake.inject_reply(&gid, "granny", "and another", root);
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "↳ 5 replies · ruffles, granny · 1 new · following"), "{}", s.join("\n"));
        // keyboard: Alt-↑ selects messages, Enter opens the selected one's thread
        for _ in 0..3 {
            app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        }
        assert_eq!(app.sel, Some(root));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "thread · 5 replies · following"), "{}", s.join("\n"));
        assert_eq!(app.thread_hint(root).new, 0, "opening it clears 'new'");
        // a narrow terminal gives the thread the whole chat area
        app.flash = None;
        let mut narrow = Terminal::new(TestBackend::new(90, 24)).unwrap();
        let s = render(&mut app, &mut narrow).await;
        let all = s.join("\n");
        assert!(s[0].contains("thread in #general"), "{all}");
        assert!(!find(&s, "scarlet breaches"), "{all}");
        assert!(find(&s, "[tahlequah@jpod → thread] "), "{all}");
    }

    #[tokio::test]
    async fn mention_rings_and_flashes() {
        let (mut app, mut term, mut rx, fake) = setup().await;
        let w = app.bufs[pos(&app, "#general")].info.id.clone();
        fake.inject(&w, "ruffles", "tahlequah, the drop is full");
        app.drain(&mut rx);
        assert!(app.take_bell());
        assert!(!app.take_bell(), "bell is one-shot");
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("mention · ruffles in #general: tahlequah, the drop is full"), "{}", s[0]);
        // A plain message: no bell.
        fake.inject(&w, "ruffles", "nothing to see");
        app.drain(&mut rx);
        assert!(!app.take_bell());
        // Bell off.
        app.submit("/set bell off").await;
        fake.inject(&w, "ruffles", "tahlequah again");
        app.drain(&mut rx);
        assert!(!app.take_bell());
    }

    #[tokio::test]
    async fn join_create_part_and_errors() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/join #songs").await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "#songs");
        app.submit("/join #rooftop").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert_eq!(app.current().info.title, "#rooftop");
        assert!(find(&s, "tahlequah created #rooftop"), "{}", s.join("\n"));
        app.submit("/part").await;
        app.drain(&mut rx);
        assert!(!app.bufs.iter().any(|b| b.info.title == "#rooftop"));
        app.submit("/frob").await;
        app.submit("/reply ffff nope").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "!! │ unknown command /frob"), "{}", s.join("\n"));
        assert!(find(&s, "no message matches"), "{}", s.join("\n"));
    }

    /// Channels are groups, not names (SPEC §8.2a): a second closed #offshore, an open #offshore
    /// next to them, and typed names resolved by tag.
    #[tokio::test]
    async fn same_name_channels_by_tag() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/join #offshore secret").await;
        app.drain(&mut rx);
        app.sync().await;
        let second = app.current().info.title.clone();
        assert!(second.starts_with("#offshore~") && second != "#offshore~n7edv4", "{second}");
        app.submit("/msg #offshore hi").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "could be any of"), "{}", s.join("\n"));
        app.submit("/msg #offshore~n7edv4 tagged hello").await;
        app.drain(&mut rx);
        // A bare /join is the open channel, even while in closed ones of that name.
        app.submit("/join #offshore").await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "#offshore");
        app.submit("/join #OFFSHORE~N7EDV4").await;
        app.drain(&mut rx);
        assert_eq!(app.current().info.title, "#offshore~n7edv4");
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "tagged hello"), "{}", s.join("\n"));
        app.submit("/join #offshore~zzz").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "at least 6 characters"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn buffer_keys_and_history() {
        let (mut app, _term, _rx, _f) = setup().await;
        // Numbered from 0: Alt-3 is buffer 3.
        app.on_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::ALT));
        assert_eq!(app.cur, 3);
        app.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert_eq!(app.cur, 4);
        app.on_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        app.on_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(app.cur, 2);
        // Alt-0 is catch-up; Esc closes it
        app.on_key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::ALT));
        assert!(app.catchup.is_some());
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.catchup.is_none());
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
        assert!(find(&s, "[#general] tahlequah: can you look at the GroupInfo"), "{all}");
        assert!(find(&s, "[search]"), "{all}");
        let y = row_of(&s, "[#general]").unwrap();
        click(&mut app, 40, y);
        assert!(app.search.is_none());
        assert_eq!(app.current().info.title, "#general");
        // scoped search and no-match
        app.submit("/search -here whistle-not-here").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "no matches for \"whistle-not-here\""), "{}", s.join("\n"));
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
        let ny = row_of(&s, "ruffles │ mailboxes").unwrap();
        let nx = s[ny as usize].find("ruffles").unwrap();
        click(&mut app, s[ny as usize][..nx].chars().count() as u16 + 1, ny);
        assert_eq!(app.input, "ruffles: ");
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
        assert!(find(&s, "[tahlequah@jpod → thread] "), "{all}");
    }

    /// The sidebar follows the core's layout (SPEC §8.10): channels by `sort` under their
    /// `section`, networks by `sort`.
    #[tokio::test]
    async fn the_sidebar_follows_my_layout() {
        let (mut app, mut term, _rx, _f) = setup().await;
        let info = |app: &App, t: &str| app.bufs[pos(app, t)].info.clone();
        let (general, offshore) = (info(&app, "#general"), info(&app, "#offshore~n7edv4"));
        app.on_event(rainshadow_core::Event::BufferUpdated(rainshadow_core::BufferInfo {
            section: Some("Mine".into()),
            sort: 1,
            ..general
        }));
        app.on_event(rainshadow_core::Event::BufferUpdated(rainshadow_core::BufferInfo { sort: 0, ..offshore }));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        let h = row_of(&s, "     Mine").unwrap_or_else(|| panic!("section header\n{all}"));
        assert!(s[h as usize + 1].contains("#general"), "{all}");
        assert!(row_of(&s, "◘offshore~n7edv4").unwrap() < h, "{all}");

        // Networks swap places.
        let nets = app.nets.clone();
        for (i, n) in nets.iter().rev().enumerate() {
            app.on_event(rainshadow_core::Event::NetworkUpdated(rainshadow_core::NetworkInfo { sort: i as u32, ..n.clone() }));
        }
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(row_of(&s, "lpod as").unwrap() < row_of(&s, "jpod as").unwrap(), "{all}");
        assert!(row_of(&s, "#watch").unwrap() < row_of(&s, "#general").unwrap(), "{all}");
    }

    #[tokio::test]
    async fn rename_mode_and_group_a_channel() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/group").await;
        app.submit("/group pod").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "#general isn't in a group"), "{all}");
        assert!(find(&s, "tahlequah filed #general under pod"), "{all}");
        // The header sits right above the grouped channel, after the ungrouped ones.
        let h = row_of(&s, "     pod").expect("group header");
        assert!(s[h as usize + 1].contains("#general"), "{all}");
        assert!(row_of(&s, "◘offshore~n7edv4").unwrap() < h, "{all}");

        app.submit("/rename Lobby").await;
        app.drain(&mut rx);
        assert_eq!(app.current().info.title, "#lobby", "the renamed buffer stays current");
        assert!(app.bufs.iter().all(|b| b.info.title != "#general"));
        app.submit("/mode invite").await;
        app.drain(&mut rx);
        app.submit("/mode").await;
        app.drain(&mut rx);
        // (the rename is weather: Alt-W unfolds it)
        app.on_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "tahlequah renamed #general to #lobby"), "{all}");
        assert!(find(&s, "has anyone seen a stale join slot"), "history came along: {all}");
        assert!(find(&s, "#lobby invite"), "{all}");
        assert!(find(&s, "#lobby is invite-only"), "{all}");

        app.submit("/ungroup").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(row_of(&s, "     pod").is_none(), "{}", s.join("\n"));

        // Closed channels can't be managed.
        app.switch_to(pos(&app, "#offshore~n7edv4"));
        app.submit("/rename #den").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "#offshore~n7edv4 is secret (not listed)"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn earlier_days_show_their_date() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        assert!(!s.join("\n").contains("Dec 06"), "today: times only");
        // The next day, the same chat is yesterday's.
        app.today_ms = Some(format::day_start_ms(T0, app.tz_offset_secs) + 86_400_000);
        let s = render(&mut app, &mut term).await;
        assert!(s.iter().any(|l| l.contains("Dec 06 ") && l.contains("blackberry")), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn avatar_command() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.submit("/avatar /no/such/picture.png").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "/no/such/picture.png:"), "{}", s.join("\n"));
        app.submit("/avatar clear").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "avatar cleared on every network"), "{}", s.join("\n"));
    }

    #[tokio::test]
    async fn list_kick_leave_pending_invites() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/list").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "channels on jpod (4):"), "{all}");
        assert!(find(&s, "    channel           kind   users  topic"), "{all}");
        assert!(find(&s, "* #offshore~n7edv4  secret     2  ops only"), "{all}");
        assert!(find(&s, "* #general          open       5"), "{all}");
        assert!(find(&s, "#shallows         invite     -  [pod] calves"), "{all}");
        app.submit("/join #shallows").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "#shallows is invite-only: ask someone in it to /invite you"), "{}", s.join("\n"));

        app.submit("/kick granny flapping").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "granny was removed from #general by tahlequah"), "{}", s.join("\n"));
        assert!(find(&s, "removed granny: flapping"), "{}", s.join("\n"));
        assert!(!app.nicklist.iter().any(|m| m.nick == "granny"), "granny left the nick list");

        app.submit("/network pending").await;
        app.submit("/network invites").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "9a1f03c2b7d4e6f0  as tahlequah"), "{all}");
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
        assert!(app.nets.iter().any(|n| n.name == "jpod"));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "run /network leave again"), "{}", s.join("\n"));
        app.submit("/network leave").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(!app.nets.iter().any(|n| n.name == "jpod"));
        assert!(!find(&s, "#general"), "{}", s.join("\n"));
        assert!(find(&s, "─ lpod as tahlequah"));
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
        app.submit("/network create kpod alice").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "no creation link on the clipboard"), "{}", s.join("\n"));
        app.submit("/network create rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=used kpod alice").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "refused the creation ticket"), "{}", s.join("\n"));
        assert!(app.nets.is_empty());
        app.submit("/network create rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=Tk9a kpod alice").await;
        app.drain(&mut rx);
        let _ = render(&mut app, &mut term).await;
        assert_eq!(app.current().info.title, "kpod");
        assert_eq!(app.nets[0].my_nick, "alice");
        app.submit("/server list").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "server http://127.0.0.1:7878"), "the link named the server: {}", s.join("\n"));
        app.submit("/help").await;
        // Longer than a screen; check the buffer, then that the end is what's shown.
        let texts: Vec<(String, String)> =
            app.current().lines.iter().map(|e| (e.line.nick.clone(), e.line.text.clone())).collect();
        for g in ["getting started", "channels and queries", "what needs you", "who can read", "moderation and membership", "client", "keys"] {
            assert!(texts.iter().any(|(n, t)| n == "==" && t == g), "group {g}: {texts:?}");
        }
        assert!(texts.iter().any(|(_, t)| t.contains("/set [<key> <value>]")), "{texts:?}");
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "/help <command> shows an example"), "{}", s.join("\n"));
        assert!(texts.iter().any(|(_, t)| t.contains("Alt-A · Alt-<")), "{texts:?}");
        // /help <command>: the example, then the shared catalog's consequences
        app.submit("/help kick").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "e.g. /kick mallory #general spam"), "{all}");
        assert!(find(&s, "what the server sees: A sealed membership change"), "{all}");
        assert!(find(&s, "undo: can't be undone:"), "{all}");
    }

    #[tokio::test]
    async fn network_kick_cascades() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "jpod"));
        app.submit("/network kick tahlequah").await;
        app.submit("/network kick blackberry too loud").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "use /network leave to leave"), "{all}");
        assert!(find(&s, "blackberry was removed from jpod by tahlequah"), "{all}");
        assert!(find(&s, "removed blackberry: too loud"), "{all}");
        assert!(!app.bufs.iter().any(|b| b.info.title == "blackberry"), "their query is dropped");
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        assert!(!app.nicklist.iter().any(|m| m.nick == "blackberry"), "cascaded out of #general");
        // ... with a seam there, and what it means
        let all = s.join("\n");
        assert!(find(&s, "<-- │ blackberry was removed from #general (no longer on the network) · 4 can r"), "{all}");
        assert!(find(&s, "│ blackberry can't read anything from here on"), "{all}");
        // Ops only.
        app.switch_to(pos(&app, "lpod"));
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
        assert!(s[0].starts_with(" #general [gid:47474747 e:7]: Salish Sea"), "{}", s.join("\n"));
        app.switch_to(pos(&app, "jpod"));
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("jpod [gid:") && s[0].contains(" e:9 g:1]"), "{}", s[0]);

        // Bare /dev prints the network; remote strings are sanitized.
        app.submit("/nick tahle\u{202e}quah").await;
        app.drain(&mut rx);
        app.submit("/dev").await;
        let texts: Vec<String> =
            app.current().lines.iter().skip_while(|e| e.line.text != "dev: jpod").map(|e| e.line.text.clone()).collect();
        let has = |needle: &str| texts.iter().any(|t| t.contains(needle));
        for needle in [
            "dev: jpod",
            "generation   1  epoch 9",
            "registered",
            "welcome      ",
            "    previous   ",
            "kp store     ",
            "invites (1):",
            "c0ffee4b1d2a3e5f  mailbox",
            "members (5):",
            "(me)",
            "#offshore~n7edv4  secret channel  gid 00000000000000000000000000000000  epoch 4  2 members",
            "join slot",
            "blackberry  query  gid",
            "server says  write key valid",
        ] {
            assert!(has(needle), "{needle:?} in {texts:#?}");
        }
        assert!(has("@tahlequah ") && !texts.iter().any(|t| t.contains('\u{202e}')), "{texts:#?}");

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
        // The same backend both times: the last buffer is the client's note (#28), not a
        // file of the TUI's own, and the fake keeps it in memory.
        let fake = FakeBackend::new(T0, false);
        let (mut app, mut term, _rx, _f) = setup_with(fake.clone(), store.clone()).await;
        app.switch_to(pos(&app, "#general"));
        app.submit("/set timestamp %H:%M:%S").await;
        app.submit("/set nick_width 8").await;
        app.submit("/set mouse off").await;
        assert_eq!(app.mouse_changed, Some(false));
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "timestamp = %H:%M:%S (saved)"), "{all}");
        // 8-wide nick column, seconds in the time column
        assert!(s.iter().any(|l| l.contains(":") && l.contains(" blackbe+ │ has anyone")), "{all}");
        app.submit("/set nick_width 99").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "bad value \"99\" for nick_width"), "{}", s.join("\n"));
        // reopen: settings and last buffer come back
        drop(app);
        let (app2, _t, _r, _f2) = setup_with(fake, store).await;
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
        // a short outage is weather in the status bar, not a banner
        assert!(s[0].contains("rainshadow v"), "{all}");
        assert!(find(&s, "[offline · 3 waiting]"), "{all}");
        // after a while out of reach, the full-width banner, in rain colours
        let long_ago = crate::app::now_ms() - crate::app::BANNER_AFTER_MS - 1;
        app.offline_since.insert(url.clone(), long_ago);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(
            s[0].starts_with(" rain over jpod, lpod · 127.0.0.1:7878 out of reach · trying again · 3 waiting"),
            "{all}"
        );
        assert_eq!(term.backend().buffer()[(1, 0)].bg, RAIN_BG);
        assert!(s[1].contains("rainshadow v"), "{all}");
        // the legacy event for the same server doesn't add a second line
        app.on_event(rainshadow_core::Event::ServerStatus { url: url.clone(), reachable: false, last_ok_ms: None });
        let lost = app.bufs[0].lines.iter().filter(|e| e.line.text.starts_with("lost 127.0.0.1")).count();
        assert_eq!(lost, 1);
        app.on_event(rainshadow_core::Event::Connectivity { server_url: url.clone(), online: true, since_ms: 2, queued: 3 });
        let s = render(&mut app, &mut term).await;
        assert!(s[0].contains("rainshadow v"), "{}", s.join("\n"));
        assert!(find(&s, "[back online · sending 3]"), "{}", s.join("\n"));
        assert!(find(&s, "is reachable again"));
        // the note goes away by itself
        app.online_flash = Some((1, "old".into()));
        let s = render(&mut app, &mut term).await;
        assert!(!find(&s, "[back online"), "{}", s.join("\n"));
        // NetworkUpdated renames the network buffer
        let mut info = app.nets.iter().find(|n| n.name == "lpod").unwrap().clone();
        info.name = "southern-residents".into();
        app.on_event(rainshadow_core::Event::NetworkUpdated(info));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "─ southe…"), "{}", s.join("\n"));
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
        assert!(find(&s, "[offline · 2 waiting]"), "{all}");
        assert!(find(&s, "tahlequah │ ◷ anyone there?  (queued)"), "{all}");
        assert!(find(&s, "◷ tahlequah waits  (queued)"), "{all}");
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
        assert!(find(&s, "✗ tahlequah waits  (not sent: kicked · /retry or /discard)"), "{all}");
        assert!(find(&s, "[1 not sent: /retry]"), "{all}");
        // back online: banner flips, queued line is sent
        app.submit("/fake online").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "[back online · sending 1]"), "{all}");
        assert!(find(&s, "tahlequah │ anyone there?"), "{all}");
        assert!(!find(&s, "⏳"), "{all}");
        // /retry puts the failed one back in the outbox: same message, now sent
        app.submit("/retry").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "sending 1 failed message(s) again"), "{all}");
        assert!(find(&s, "* │ tahlequah waits"), "{all}");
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
    async fn offline_at_launch_shows_from_the_first_frame() {
        let fake = FakeBackend::new(T0, false);
        crate::backend::Backend::simulate_offline(&fake, true);
        let (mut app, mut term, _rx, _f) = setup_with(fake, Store::new(None)).await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[offline]"), "{}", s.join("\n"));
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
        for c in "son".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        render(&mut app, &mut term).await; // loads members and the directory
        // #songs isn't joined yet: choosing it joins it
        assert_eq!(app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).as_deref(), Some("/join #songs"));
        assert!(app.palette.is_none());
        app.submit("/join #songs").await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "#songs");
        // now it's a buffer: choosing it just switches
        app.switch_to(0);
        app.on_key(ctrl('k'));
        for c in "son".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert!(app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).is_none());
        assert_eq!(app.current().info.title, "#songs");

        // @ lists people: one without a DM yet runs /query on their network
        app.on_key(ctrl('g'));
        for c in "@ruf".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        render(&mut app, &mut term).await; // loads the members
        let line = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
        assert_eq!(line, "/query ruffles");
        app.submit(&line).await;
        app.drain(&mut rx);
        app.sync().await;
        assert_eq!(app.current().info.title, "ruffles");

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
        let y = s.iter().position(|l| l.contains("# #general  jpod")).unwrap_or_else(|| panic!("{}", s.join("\n"))) as u16;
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
        let dm = row_of(&s, "  blackberry").unwrap();
        assert!(row_of(&s, "  ◘offshore").unwrap() < div && div + 1 == dm, "{all}");
        // the divider isn't a buffer; the row below it still is
        click(&mut app, 3, div);
        assert_eq!(app.cur, 0);
        click(&mut app, 3, dm);
        assert_eq!(app.current().info.title, "blackberry");
    }

    /// §0: start in catch-up when something is for me; it lists it by network with reasons
    /// and msgids, `/reply` works from it, a click goes there, `/done` clears it.
    #[tokio::test]
    async fn catch_up_opens_at_start_when_something_is_for_you() {
        let (mut app, mut term, mut rx, _f) = setup_with(FakeBackend::new(T0, false), Store::new(None)).await;
        assert!(app.catchup.is_some());
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(s[0].contains("catch-up · what's new everywhere"), "{all}");
        assert!(find(&s, "] [catch-up] [for you:"), "{all}");
        assert!(find(&s, "│─ jpod ─"), "{all}");
        assert!(find(&s, "  for you"), "{all}");
        assert!(find(&s, "    blackberry · direct: can you check it before dawn?"), "{all}");
        assert!(find(&s, "    #general · mentions you · blackberry: tahlequah: can you look"), "{all}");
        assert!(find(&s, "    #general · a thread you follow · ruffles: it came back"), "{all}");
        assert!(find(&s, "  also here"), "{all}");
        assert!(find(&s, "    #general · 3 new"), "{all}");
        assert!(find(&s, "Nobody is told."), "{all}");
        // /reply <id> from here answers in the line's own buffer
        let id = app.catchup_data().for_you.iter().find(|f| f.line.text.starts_with("can you check")).unwrap().line.id.unwrap();
        app.submit(&format!("/reply {} on my way", &id.to_hex()[..6])).await;
        app.drain(&mut rx);
        let q = pos(&app, "blackberry");
        assert!(app.bufs[q].lines.iter().any(|e| e.line.text == "on my way" && e.line.reply_to == Some(id)));
        // a click on a line goes to its buffer
        let s = render(&mut app, &mut term).await;
        let y = row_of(&s, "#general · mentions you").unwrap();
        click(&mut app, 40, y);
        assert!(app.catchup.is_none());
        assert_eq!(app.current().info.title, "#general");
        // /done in catch-up marks everything read, here only
        app.open_catchup();
        app.submit("/done").await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(app.current().lines.iter().any(|e| e.line.text.ends_with("read, on this machine only; nobody is told")));
        assert!(!find(&s, "[for you:"), "{all}");
        assert!(find(&s, "nothing new anywhere"), "{all}");
        // /set catchup off: start in the last buffer instead
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(crate::config::CONF_FILE), "catchup = off\n").unwrap();
        let (app2, _t, _r, _f2) = setup_with(FakeBackend::new(T0, false), Store::new(Some(dir.path().into()))).await;
        assert!(app2.catchup.is_none());
    }

    /// Select mode: Alt-↑ picks a line, then single letters act on it (same as the app).
    #[tokio::test]
    async fn select_mode_letters() {
        let (mut app, mut term, mut rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        let newest = app.sel.unwrap();
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, &format!(" {}  r reply · t thread · + react · e edit · y copy id · u unread · i info", &newest.to_hex()[..6])), "{all}");
        // plain ↑ moves the selection (not input history) while selecting
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        let older = app.sel.unwrap();
        assert_ne!(older, newest);
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.sel, Some(newest));
        // e on someone else's line says no; + starts a reaction
        app.on_key(key('e'));
        app.on_key(key('+'));
        let short = &newest.to_hex()[..6];
        assert_eq!(app.input, format!("/react {short} "));
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "you can only edit your own messages"), "{}", s.join("\n"));
        app.input.clear();
        app.cursor = 0;
        // i asks why: the message's path
        let line = app.on_key(key('i')).unwrap();
        assert_eq!(line, format!("/why {short}"));
        app.submit(&line).await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, &format!("== │ why {short}")), "{all}");
        assert!(find(&s, "sealed by its sender for the people in here at the time"), "{all}");
        assert!(find(&s, "sent to 127.0.0.1:7878, which keeps the sealed copy 14 days"), "{all}");
        assert!(find(&s, "can't know who read it"), "{all}");
        // my own line: e puts it in the input to edit; /why says who it was sealed for
        app.sel = None;
        app.submit("mine to fix").await;
        app.drain(&mut rx);
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        app.on_key(key('e'));
        let mine = app.sel.unwrap();
        assert_eq!(app.input, format!("/edit {} mine to fix", &mine.to_hex()[..6]));
        app.input.clear();
        app.cursor = 0;
        app.submit(&format!("/why {}", &mine.to_hex()[..6])).await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "sealed at "), "{}", s.join("\n"));
        assert!(find(&s, "who: blackberry, granny, ruffles, scarlet and"), "{}", s.join("\n"));
        // t opens its thread with the input staying in the channel; r puts it on the thread
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        app.on_key(key('t'));
        let _ = render(&mut app, &mut term).await;
        assert!(app.thread.is_some() && !app.thread_focused());
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(key('r'));
        let _ = render(&mut app, &mut term).await;
        assert!(app.thread_focused());
        // typing a letter that isn't a key just types
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        app.on_key(key('h'));
        assert_eq!(app.input, "h");
        assert!(app.sel.is_none());
        // u marks unread from it
        app.input.clear();
        app.cursor = 0;
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        let sel = app.sel.unwrap();
        assert_eq!(app.on_key(key('u')), Some(format!("/unread {}", &sel.to_hex()[..6])));
    }

    /// The one dim line above the input while typing a /command: its signature and the
    /// shared catalog's sentence with what's typed so far.
    #[tokio::test]
    async fn command_receipt_above_the_input() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        for c in "/kick granny".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(s[28].starts_with(" /kick <nick> [#chan] [reason] · can't be undone · Removes granny from #general"), "{all}");
        assert!(s[29].starts_with("[tahlequah@jpod] /kick granny"), "{all}");
        assert_eq!(s[28].matches("/help kick").count(), 0, "too long for 120 columns: truncated");
        assert!(app.receipt().unwrap().ends_with(" · /help kick"));
        // without catalog text: just the signature
        app.input = "/search".into();
        let s = render(&mut app, &mut term).await;
        assert!(s[28].starts_with(" /search <text> · /search -here <text> · search local history"), "{}", s.join("\n"));
        // nothing above the input otherwise
        app.input = "hello".into();
        let s = render(&mut app, &mut term).await;
        assert!(s[28].starts_with("[") && s[29].starts_with("[tahlequah@jpod] hello"), "{}", s.join("\n"));
        // Tab completes a command name
        app.input = "/catc".into();
        app.cursor = 5;
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.input, "/catchup ");
    }

    /// C15, C17, C18, C20 and /privacy from the input line.
    #[tokio::test]
    async fn follow_notify_highlight_verify_privacy_invite() {
        let (mut app, mut term, mut rx, fake) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let root = app.current().lines.iter().find(|e| e.line.text.starts_with("has anyone")).unwrap().line.id.unwrap();
        let p = root.to_hex()[..6].to_string();
        app.submit(&format!("/unfollow {p}")).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, &format!("stopped following the thread {p}")), "{all}");
        assert!(!find(&s, "· following"), "{all}");
        app.submit(&format!("/follow {p}")).await;
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "↳ 3 replies · ruffles, granny · following"), "{}", s.join("\n"));

        // highlight words count as mentions and light up
        app.submit("/highlight add GroupInfo").await;
        app.submit("/highlight").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "added “GroupInfo”; lines with it count as mentions on jpod"), "{all}");
        assert!(find(&s, "highlight words on jpod: GroupInfo (on this machine only)"), "{all}");
        let w = app.current_id();
        app.switch_to(0);
        fake.inject(&w, "ruffles", "the groupinfo slot again");
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "[for you: 1 #general"), "{}", s.join("\n"));
        app.switch_to(pos(&app, "#general"));
        app.flash = None;
        let s = render(&mut app, &mut term).await;
        let row = row_of(&s, "the groupinfo slot again").unwrap() as usize;
        let lit = (0..term.backend().buffer().area.width).any(|x| {
            let c = &term.backend().buffer()[(x, row as u16)];
            c.symbol() == "g" && c.fg == crate::theme::accent()
        });
        assert!(lit, "{}", s[row]);

        // notify levels
        app.submit("/notify").await;
        app.submit("/notify you").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "#general notifies on every new line"), "{all}");
        assert!(find(&s, "#general now notifies only for what's for you"), "{all}");

        // compared marks: ✓ in the member list, loud when the key changes
        app.submit("/verify blackberry").await;
        app.show_nicks = true;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "marked blackberry as compared: "), "{all}");
        assert!(find(&s, "@blackberry ✓"), "{all}");
        let net = app.cur_net().unwrap();
        fake.rekey(net, "blackberry");
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "blackberry's key is not the one you compared"), "{all}");
        assert!(find(&s, "@blackber… new key!"), "{all}");
        app.submit("/unverify blackberry").await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, "forgot that you compared blackberry"), "{}", s.join("\n"));

        // someone admitted on my invite: the comparison lands where I'm looking, with the
        // command that records it, and /verify by their short id works right away
        fake.admit_on_invite(net, "scarlet", Some("Scarlet"));
        app.drain(&mut rx);
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "scarlet is in (the invite for Scarlet): compare"), "{all}");
        assert!(find(&s, "out loud, then /verify "), "{all}");
        assert!(find(&s, "they read you theirs; it should be:"), "{all}");
        assert!(find(&s, "you read them yours:"), "{all}");
        assert!(find(&s, "until their nick arrives"), "{all}");
        let shown = all
            .rsplit("then /verify ")
            .next()
            .and_then(|r| r.split_whitespace().next())
            .map(str::to_string)
            .unwrap();
        assert_eq!(shown.len(), 8, "{shown}");
        app.submit(&format!("/verify {shown}")).await;
        let s = render(&mut app, &mut term).await;
        assert!(find(&s, &format!("marked {shown} as compared: ")), "{}", s.join("\n"));

        // /privacy: this buffer, the server, the network, this machine
        app.show_nicks = false;
        app.switch_to(pos(&app, "#offshore~n7edv4"));
        app.submit("/privacy").await;
        let s = render(&mut app, &mut term).await;
        let all = s.join("\n");
        assert!(find(&s, "who sees what in #offshore~n7edv4"), "{all}");
        assert!(find(&s, "nobody else on jpod knows #offshore~n7edv4 exists"), "{all}");
        app.submit("/privacy server").await;
        app.submit("/privacy here").await;
        let texts: Vec<String> = app.current().lines.iter().map(|e| e.line.text.clone()).collect();
        assert!(texts.iter().any(|t| t.contains("who is with whom")), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("what this machine keeps")), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("not encrypted at rest")), "{texts:?}");

        // /network invite <note>: the steps, my fingerprint in groups of four, the note kept here
        app.submit("/network invite granny's sister").await;
        app.submit("/network invites").await;
        let texts: Vec<String> = app.current().lines.iter().map(|e| e.line.text.clone()).collect();
        assert!(texts.iter().any(|t| t == "invite for granny's sister: five steps"), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("  → 2. send it to them privately")), "{texts:?}");
        let fp = texts.iter().find(|t| t.starts_with("read this out loud")).unwrap();
        assert_eq!(fp.matches('\u{a0}').count(), 7, "{fp}");
        assert!(texts.iter().any(|t| t.contains("open  made") && t.ends_with("for granny's sister")), "{texts:?}");
    }

    /// Mentions light the nick word, not the line; the divider and folds use the accent.
    #[tokio::test]
    async fn mention_lights_the_word_and_the_divider_is_alpenglow() {
        let (mut app, mut term, _rx, _f) = setup().await;
        app.switch_to(pos(&app, "#general"));
        let s = render(&mut app, &mut term).await;
        let buf = term.backend().buffer().clone();
        let row = row_of(&s, "tahlequah: can you look").unwrap();
        let x0 = s[row as usize].find("tahlequah: can").unwrap();
        let x0 = s[row as usize][..x0].chars().count() as u16;
        assert_eq!(buf[(x0, row)].fg, crate::theme::accent(), "the nick word");
        assert_ne!(buf[(x0 + 10, row)].fg, crate::theme::accent(), "not the rest of the line");
        let d = row_of(&s, "── 3 new since").unwrap();
        assert_eq!(buf[(30, d)].fg, crate::theme::accent());
        assert_ne!(buf[(30, d)].fg, Color::Red);
    }

    /// `cargo test -p rainshadow-tui dump -- --ignored --nocapture` prints the screens.
    #[tokio::test]
    #[ignore]
    async fn dump() {
        // 80×24, the smallest terminal it's designed for: catch-up at start, then #general.
        let (mut app, _term, mut _rx, _f) = setup_with(FakeBackend::new(T0, false), Store::new(None)).await;
        let mut small = Terminal::new(TestBackend::new(80, 24)).unwrap();
        println!("{}", render(&mut app, &mut small).await.join("\n"));
        app.switch_to(pos(&app, "#general"));
        println!("{}", render(&mut app, &mut small).await.join("\n"));
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        println!("{}", render(&mut app, &mut small).await.join("\n"));
        app.sel = None;
        app.input = "/kick granny".into();
        println!("{}", render(&mut app, &mut small).await.join("\n"));
        app.input.clear();
        let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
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
