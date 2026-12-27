//! Turning [`ChatLine`]s into wrapped, styled terminal lines, IRC style:
//!
//! ```text
//! 14:02        alice │ anyone seen the GroupInfo slot go stale?  ·3fa9c1
//!                    │ ↳ alice: anyone seen the GroupInfo…
//! 14:03          bob │ yes, see #ops  [2 replies]  ·77b0e2
//! 14:03            * │ carol breaches approvingly
//! 14:04          --> │ dave joined #general
//! ```
//! Pure functions only; rendering tests live in `ui`.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use rainshadow_commands::markdown as md;
use rainshadow_core::{BufferId, ChatLine, LineKind};

use crate::theme;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Default width of the right-aligned nick column (`/set nick_width`).
pub const NICK_W: usize = 12;
/// Default time format (`/set timestamp`).
pub const TIME_FMT: &str = "%H:%M";
/// Default format for lines from before today (`/set timestamp_old`).
pub const OLD_TIME_FMT: &str = "%b %d %H:%M";

const DAY_MS: i64 = 86_400_000;

/// The start of the local day `now_ms` falls in, in a timezone `offset_secs` east of UTC.
pub fn day_start_ms(now_ms: u64, offset_secs: i32) -> u64 {
    let off = offset_secs as i64 * 1000;
    let local = now_ms as i64 + off;
    (local.div_euclid(DAY_MS) * DAY_MS - off).max(0) as u64
}
/// Hex chars of the msgid shown for `/reply` etc.
pub const ID_CHARS: usize = 6;
/// The clickable button in the right-hand gutter that opens a message's thread.
pub const REPLY_BTN: &str = "[reply]";
/// After a shared file's name: how to save it (select the line, `s`; or click), and once
/// it's saved this session, that it is.
pub const SAVE_HINT: &str = "s save";
pub const SAVED_HINT: &str = "saved ✓";
/// Colour of a shared file's name (clicks look for it).
pub const FILE_FG: Color = Color::LightCyan;

/// Remote strings (nicks, text, topics, reactions, network names) as safe to draw:
/// no control characters and no bidi/zero-width tricks (security review L2). Ratatui
/// already drops control characters; this also drops the invisible reordering ones.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| (*c == '\n' || !c.is_control()) && !rainshadow_core::is_format_char(*c))
        .collect()
}

/// Stable per-nick colour (FNV-1a over the lowercase nick; the desktop app's slot).
pub fn nick_color(nick: &str) -> Color {
    theme::nick_slot(theme::nick_index(nick))
}

/// Format a ms timestamp with a strftime `fmt` in a timezone `offset_secs` east of UTC.
/// `fmt` must already be validated (`config::valid_time_format`); bad input falls back to
/// `%H:%M` rather than panicking.
pub fn fmt_time(ts_ms: u64, offset_secs: i32, fmt: &str) -> String {
    use jiff::tz::{Offset, TimeZone};
    let fmt = if crate::config::valid_time_format(fmt) { fmt } else { TIME_FMT };
    let tz = TimeZone::fixed(Offset::from_seconds(offset_secs).unwrap_or(Offset::UTC));
    let ts = i64::try_from(ts_ms).ok().and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok());
    match ts {
        Some(t) => jiff::fmt::strtime::format(fmt, &t.to_zoned_datetime(tz)).unwrap_or_else(|_| "--:--".into()),
        None => "--:--".into(),
    }
}

/// Truncate to `w` display columns, appending `…` if cut.
pub fn truncate(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw + 1 > w {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

/// Truncate styled spans to `w` display columns, appending `…` if cut.
pub fn truncate_spans(spans: Vec<Span<'static>>, w: usize) -> Vec<Span<'static>> {
    let total: usize = spans.iter().map(|s| s.content.width()).sum();
    if total <= w {
        return spans;
    }
    let mut out = Vec::new();
    let mut used = 0;
    for s in spans {
        let sw = s.content.width();
        if used + sw < w {
            used += sw;
            out.push(s);
            continue;
        }
        let t = truncate(&s.content, w - used);
        out.push(Span::styled(t, s.style));
        break;
    }
    out
}

/// Fit a nick into a `w`-wide column (weechat-style `+` when truncated), right-aligned.
pub fn nick_cell(nick: &str, w: usize) -> String {
    let n = if nick.width() > w {
        let mut s = String::new();
        let mut used = 0;
        for c in nick.chars() {
            let cw = c.width().unwrap_or(0);
            if used + cw + 1 > w {
                break;
            }
            s.push(c);
            used += cw;
        }
        s.push('+');
        s
    } else {
        nick.to_string()
    };
    format!("{}{}", " ".repeat(w.saturating_sub(n.width())), n)
}

/// Is this line drawn highlighted (yellow)? Mentions come from the core
/// (`ChatLine::mentions_me`). In a query every incoming line "mentions" me for unread and
/// bell purposes, but highlighting every line there would be noise, so queries don't.
pub fn is_highlighted(l: &ChatLine) -> bool {
    l.mentions_me && !l.mine && l.kind != LineKind::Notice && !matches!(l.buffer, BufferId::Query { .. })
}

/// How to render one line.
#[derive(Clone, Debug)]
pub struct LineCtx<'a> {
    /// Show the dimmed msgid suffix.
    pub show_ids: bool,
    /// UTC offset for timestamps.
    pub tz_offset_secs: i32,
    /// strftime format for the time column.
    pub time_fmt: &'a str,
    /// Format for lines from before `today_ms` (date and time), when the pane shows any;
    /// `None`: every line uses `time_fmt` and the column stays narrow.
    pub old_fmt: Option<&'a str>,
    /// Start of today, local time (ms).
    pub today_ms: u64,
    /// Nick column width.
    pub nick_w: usize,
    /// Parent `(nick, text)` if this line is a reply and the parent is known.
    pub parent: Option<(&'a str, &'a str)>,
    /// Client-side error line (red).
    pub error: bool,
    /// Hide the `↳` quote (used inside the thread view, where context is obvious).
    pub no_quote: bool,
    /// Tag shown before the text (search results: the buffer the line is in).
    pub tag: Option<&'a str>,
    /// My message, queued while the server is unreachable: dimmed, `⏳`.
    pub pending: bool,
    /// My message that couldn't be sent, and why: red, with `/retry` · `/discard`.
    pub failed: Option<&'a str>,
    /// The thread under this root, as a sentence under the message.
    pub thread: Option<&'a ThreadHint>,
    /// Give messages a `[reply]` button in the right-hand gutter (channel pane).
    pub reply_btn: bool,
    /// Words drawn in the accent where they appear (my nick, highlight words).
    pub me_words: &'a [String],
    /// Same sender as the line above, moments later: leave the nick column blank.
    pub run: bool,
    /// The line's file was saved this session.
    pub saved: bool,
}

/// What the line under a thread root says: `↳ 3 replies · ruffles, granny · 1 new · following`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadHint {
    /// Who replied, in order of first reply (from what's loaded).
    pub repliers: Vec<String>,
    /// Replies I haven't seen.
    pub new: usize,
    pub following: bool,
}

impl Default for LineCtx<'_> {
    fn default() -> Self {
        LineCtx {
            show_ids: false,
            tz_offset_secs: 0,
            time_fmt: TIME_FMT,
            old_fmt: None,
            today_ms: 0,
            nick_w: NICK_W,
            parent: None,
            error: false,
            no_quote: false,
            tag: None,
            pending: false,
            failed: None,
            thread: None,
            reply_btn: false,
            me_words: &[],
            run: false,
            saved: false,
        }
    }
}

impl LineCtx<'_> {
    /// Width of the time column (including its trailing space).
    pub fn time_w(&self) -> usize {
        let w = |f| fmt_time(0, 0, f).width();
        w(self.time_fmt).max(self.old_fmt.map_or(0, w)) + 1
    }
    /// A line's time cell, without the trailing space: the time today, date and time before
    /// (with `old_fmt`), right-aligned to the column.
    pub fn stamp(&self, ts_ms: u64) -> String {
        let fmt = match self.old_fmt {
            Some(f) if ts_ms < self.today_ms => f,
            _ => self.time_fmt,
        };
        let s = fmt_time(ts_ms, self.tz_offset_secs, fmt);
        let pad = (self.time_w() - 1).saturating_sub(s.width());
        format!("{}{s}", " ".repeat(pad))
    }
    /// Columns before the text: time + nick column + ` │ `.
    pub fn prefix_w(&self) -> usize {
        self.time_w() + self.nick_w + 3
    }
    /// Widths of the right-hand gutter columns in a `width`-wide pane, each including its
    /// leading space: (msgid, `[reply]`). Zero when hidden or there isn't room.
    pub fn gutter_w(&self, width: usize) -> (usize, usize) {
        let min = self.prefix_w() + 30;
        let id = if self.show_ids && width >= min { ID_CHARS + 1 } else { 0 };
        let reply = if self.reply_btn && width > min + id + REPLY_BTN.width() { REPLY_BTN.width() + 1 } else { 0 };
        (id, reply)
    }
}

/// Format one chat line into display lines that fit `width` columns.
pub fn format_line(l: &ChatLine, ctx: &LineCtx<'_>, width: usize) -> Vec<Line<'static>> {
    // Right-hand gutter (` 3fa9c1 [reply]`), each column only if there is room for it.
    // Lines without a msgid (client notices, unsent lines) have nothing there: full width.
    let prefix_w = ctx.prefix_w();
    let gutter = ctx.time_w() + ctx.nick_w;
    let nick_w = ctx.nick_w;
    let (id_col, reply_col) = if l.id.is_some() { ctx.gutter_w(width) } else { (0, 0) };
    let text_w = width.saturating_sub(prefix_w + id_col + reply_col).max(10);
    // Only sent messages can be replied to; notices are the client talking.
    let can_reply = l.id.is_some() && l.kind != LineKind::Notice && !ctx.pending && ctx.failed.is_none();
    let dim = Style::default().fg(theme::muted());
    let sep = Span::styled(" │ ", dim);
    let time = Span::styled(format!("{} ", ctx.stamp(l.ts_ms)), dim);
    let mut out = Vec::new();

    // ↳ quote of the parent, above the reply.
    if let (Some(_), Some((pnick, ptext)), false) = (l.reply_to, ctx.parent, ctx.no_quote) {
        let pnick = clean(pnick);
        let pnick = pnick.as_str();
        let q = truncate(&clean(&first_line(&md::plain(ptext))), text_w.saturating_sub(pnick.width() + 4));
        out.push(Line::from(vec![
            Span::raw(" ".repeat(gutter)),
            sep.clone(),
            Span::styled("↳ ", dim),
            Span::styled(format!("{pnick}: "), Style::default().fg(nick_color(pnick))),
            Span::styled(q, dim.add_modifier(Modifier::ITALIC)),
        ]));
    } else if l.reply_to.is_some() && ctx.parent.is_none() && !ctx.no_quote {
        out.push(Line::from(vec![
            Span::raw(" ".repeat(gutter)),
            sep.clone(),
            Span::styled("↳ (earlier message)", dim.add_modifier(Modifier::ITALIC)),
        ]));
    }

    let highlight = is_highlighted(l);
    // A mention: the nick word(s) in the accent, and the column rule beside it too.
    let word_st = Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD);
    let sep = if highlight { Span::styled(" │ ", Style::default().fg(theme::accent())) } else { sep };

    let nick = clean(&l.nick);
    let text = clean(&l.text);
    // Nick column, and the body as blocks: (first-row prefix, continuation prefix, spans).
    // Messages are markdown; notices (client and system lines) are verbatim.
    let (nick_span, mut blocks): (Span<'static>, Vec<RowBlock>) = match l.kind {
        LineKind::Privmsg => {
            let mut st = Style::default().fg(nick_color(&nick));
            if l.mine {
                st = st.add_modifier(Modifier::BOLD);
            }
            let body_st = if ctx.error { Style::default().fg(theme::danger()) } else { Style::default() };
            let shown = if ctx.run { String::new() } else { nick.clone() };
            (Span::styled(nick_cell(&shown, nick_w), st), md_blocks(&text, body_st))
        }
        LineKind::Action => {
            let body_st = Style::default().add_modifier(Modifier::ITALIC);
            let mut blocks = md_blocks(&text, body_st);
            blocks[0].2.insert(0, Span::styled(format!("{nick} "), Style::default().fg(nick_color(&nick))));
            (
                Span::styled(nick_cell("*", nick_w), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                blocks,
            )
        }
        LineKind::Notice => {
            let marker = if nick.is_empty() { "--" } else { nick.as_str() };
            let (mst, bst) = if ctx.error {
                (Style::default().fg(theme::danger()).add_modifier(Modifier::BOLD), Style::default().fg(theme::danger()))
            } else {
                let c = match marker {
                    "-->" => theme::sage(),
                    "<--" => theme::muted(),
                    _ => theme::rain(),
                };
                (Style::default().fg(c), Style::default().fg(Color::Gray))
            };
            (Span::styled(nick_cell(marker, nick_w), mst), vec![(vec![], vec![], vec![Span::styled(text.clone(), bst)])])
        }
    };
    if highlight && !ctx.me_words.is_empty() {
        for b in blocks.iter_mut() {
            b.2 = mark_words(std::mem::take(&mut b.2), ctx.me_words, word_st);
        }
    }

    // A shared file: `📎 name · size` before the caption, and how to get it.
    if let Some(f) = &l.file {
        let mut spans = vec![Span::styled(
            format!("📎 {} · {}", clean(&f.name), rainshadow_core::files::human_size(f.size)),
            Style::default().fg(FILE_FG).add_modifier(Modifier::BOLD),
        )];
        if l.id.is_some() {
            spans.push(Span::styled(format!("  {}", if ctx.saved { SAVED_HINT } else { SAVE_HINT }), dim));
        }
        if !text.is_empty() {
            spans.push(Span::raw("  "));
        }
        let b = &mut blocks[0].2;
        b.splice(0..0, spans);
    }
    if let Some(tag) = ctx.tag {
        blocks[0].2.insert(0, Span::styled(format!("[{}] ", clean(tag)), Style::default().fg(theme::rain())));
    }
    let nick_span = if ctx.pending || ctx.failed.is_some() {
        // Not on the server yet: the whole line is weather (queued) or red rock (failed).
        let st = if ctx.failed.is_some() {
            Style::default().fg(theme::danger())
        } else {
            Style::default().fg(theme::rain()).add_modifier(Modifier::ITALIC)
        };
        let mark = if ctx.failed.is_some() { "✗ " } else { "◷ " };
        for b in blocks.iter_mut() {
            for sp in b.0.iter_mut().chain(b.1.iter_mut()).chain(b.2.iter_mut()) {
                sp.style = st;
            }
        }
        blocks[0].2.insert(0, Span::styled(mark, st));
        let last = &mut blocks.last_mut().expect("at least one block").2;
        match ctx.failed {
            Some(why) => last.push(Span::styled(
                format!("  (not sent: {} · /retry or /discard)", clean(why)),
                Style::default().fg(theme::danger()),
            )),
            None => last.push(Span::styled("  (queued)", Style::default().fg(theme::rain()))),
        }
        Span::styled(nick_span.content, st)
    } else {
        nick_span
    };
    let body = &mut blocks.last_mut().expect("at least one block").2;
    if l.edited {
        body.push(Span::styled(" (edited)", dim));
    }
    for r in &l.reactions {
        // Non-breaking space: a reaction never wraps between its emoji and count.
        body.push(Span::styled(
            format!(" [{}\u{a0}{}]", clean(&r.emoji), r.nicks.len()),
            Style::default().fg(Color::LightMagenta),
        ));
    }
    let mut first = true;
    for (p_first, p_cont, spans) in blocks {
        let pw = p_first.iter().map(|s| s.content.width()).sum::<usize>();
        for (ci, chunk) in wrap_spans(spans, text_w.saturating_sub(pw).max(4)).into_iter().enumerate() {
            let mut row = if first {
                vec![time.clone(), nick_span.clone(), sep.clone()]
            } else {
                vec![Span::raw(" ".repeat(gutter)), sep.clone()]
            };
            row.extend(if ci == 0 { p_first.clone() } else { p_cont.clone() });
            let used: usize = pw + chunk.iter().map(|s| s.content.width()).sum::<usize>();
            row.extend(chunk);
            if first
                && id_col + reply_col > 0
                && let Some(id) = l.id
            {
                row.push(Span::raw(" ".repeat(text_w.saturating_sub(used))));
                if id_col > 0 {
                    row.push(Span::styled(format!(" {}", &id.to_hex()[..ID_CHARS]), dim));
                }
                if reply_col > 0 && can_reply {
                    row.push(Span::raw(" "));
                    row.push(Span::styled(REPLY_BTN, Style::default().fg(Color::Gray)));
                }
            }
            first = false;
            out.push(Line::from(row));
        }
    }
    // The thread under a root, as a sentence: `↳ 3 replies · ruffles, granny · 1 new`.
    if l.reply_count > 0
        && let Some(hint) = ctx.thread
    {
        let mut row = vec![Span::raw(" ".repeat(gutter)), sep.clone()];
        row.extend(thread_hint(l.reply_count, hint, text_w));
        out.push(Line::from(row));
    }
    out
}

/// `↳ 3 replies · ruffles, granny · 1 new · following`, fitted to `w` columns (names go first).
pub fn thread_hint(count: usize, h: &ThreadHint, w: usize) -> Vec<Span<'static>> {
    let muted = Style::default().fg(theme::muted());
    let s = if count == 1 { "reply" } else { "replies" };
    let head = format!("↳ {count} {s}");
    let new = (h.new > 0).then(|| format!(" · {} new", h.new));
    let follow = if h.following { " · following" } else { "" };
    let fixed = head.width() + new.as_ref().map_or(0, |n| n.width()) + follow.width();
    let mut spans = vec![Span::styled(head, muted)];
    if !h.repliers.is_empty() && fixed + 6 < w {
        let names = truncate(&h.repliers.iter().map(|n| clean(n)).collect::<Vec<_>>().join(", "), w - fixed - 3);
        spans.push(Span::styled(format!(" · {names}"), muted));
    }
    if let Some(n) = new {
        spans.push(Span::styled(n, Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD)));
    }
    if !follow.is_empty() {
        spans.push(Span::styled(follow, muted));
    }
    spans
}

/// Columns of a shared file's name and its save hint in a formatted row (end exclusive),
/// for clicks: from the first span in the file colour through the hint after it.
pub fn file_cols(row: &Line<'_>) -> Option<(u16, u16)> {
    let is_file = |sp: &Span<'_>| sp.style.fg == Some(FILE_FG);
    let start = row.spans.iter().position(is_file)?;
    let x0: usize = row.spans[..start].iter().map(|s| s.content.width()).sum();
    let mut end = start;
    while end + 1 < row.spans.len() && is_file(&row.spans[end + 1]) {
        end += 1;
    }
    if let Some(next) = row.spans.get(end + 1)
        && matches!(next.content.trim(), SAVE_HINT | SAVED_HINT)
    {
        end += 1;
    }
    let x1 = x0 + row.spans[start..=end].iter().map(|s| s.content.width()).sum::<usize>();
    Some((x0 as u16, x1 as u16))
}

/// Re-style every whole-word, ASCII-case-insensitive occurrence of `words` in `spans`.
pub fn mark_words(spans: Vec<Span<'static>>, words: &[String], st: Style) -> Vec<Span<'static>> {
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out = Vec::new();
    for sp in spans {
        let t = sp.content.to_string();
        let mut last = 0;
        let mut i = 0;
        while i < t.len() {
            let hit = words.iter().filter(|w| !w.is_empty()).find_map(|w| {
                let end = i + w.len();
                let cand = t.get(i..end)?;
                let ok = cand.eq_ignore_ascii_case(w)
                    && !is_word(t[..i].chars().next_back())
                    && !is_word(t[end..].chars().next());
                ok.then_some(end)
            });
            match hit {
                Some(end) => {
                    if last < i {
                        out.push(Span::styled(t[last..i].to_string(), sp.style));
                    }
                    out.push(Span::styled(t[i..end].to_string(), sp.style.patch(st)));
                    last = end;
                    i = end;
                }
                None => i += t[i..].chars().next().map_or(1, char::len_utf8),
            }
        }
        if last < t.len() {
            out.push(Span::styled(t[last..].to_string(), sp.style));
        }
    }
    out
}

/// One block of a message body: (prefix on its first row, prefix on wrapped rows, spans).
type RowBlock = (Vec<Span<'static>>, Vec<Span<'static>>, Vec<Span<'static>>);

const CODE_FG: Color = Color::Indexed(180);
const CODE_BG: Color = Color::Indexed(236);
const LINK_FG: Color = Color::LightBlue;

/// Inline markdown spans → styled spans on top of `base`. A link whose text isn't its URL
/// shows the URL after it (dimmed), so link text can't disguise where it points.
pub fn md_spans(spans: &[md::Span], base: Style) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    for s in spans {
        let mut st = base;
        if s.bold {
            st = st.add_modifier(Modifier::BOLD);
        }
        if s.italic {
            st = st.add_modifier(Modifier::ITALIC);
        }
        if s.strike {
            st = st.add_modifier(Modifier::CROSSED_OUT);
        }
        if s.code {
            st = st.fg(CODE_FG).bg(CODE_BG);
        }
        if s.link.is_some() {
            st = st.fg(LINK_FG).add_modifier(Modifier::UNDERLINED);
        }
        out.push(Span::styled(s.text.clone(), st));
        if let Some(url) = &s.link
            && *url != s.text
        {
            out.push(Span::styled(format!(" ({url})"), Style::default().fg(Color::DarkGray)));
        }
    }
    out
}

/// Message text → blocks to wrap, with list/quote prefixes and code lines.
fn md_blocks(text: &str, base: Style) -> Vec<RowBlock> {
    let dim = Style::default().fg(Color::DarkGray);
    let mut out: Vec<RowBlock> = Vec::new();
    for b in md::parse(text) {
        match &b {
            md::Block::Para { spans } => out.push((vec![], vec![], md_spans(spans, base))),
            md::Block::Heading { level, spans } => {
                let mut st = base.add_modifier(Modifier::BOLD);
                if *level == 1 {
                    st = st.add_modifier(Modifier::UNDERLINED);
                }
                out.push((vec![], vec![], md_spans(spans, st)));
            }
            md::Block::Quote { spans } => {
                let bar = vec![Span::styled("▎ ", dim)];
                out.push((bar.clone(), bar, md_spans(spans, base.fg(Color::Gray))));
            }
            md::Block::Bullet { indent, spans } => {
                let pad = "  ".repeat(*indent as usize);
                let mark = if *indent == 0 { "• " } else { "◦ " };
                out.push((
                    vec![Span::styled(format!("{pad}{mark}"), dim)],
                    vec![Span::raw(format!("{pad}  "))],
                    md_spans(spans, base),
                ));
            }
            md::Block::Ordered { indent, marker, spans } => {
                let pad = "  ".repeat(*indent as usize);
                let w = marker.width() + 1;
                out.push((
                    vec![Span::styled(format!("{pad}{marker} "), dim)],
                    vec![Span::raw(format!("{pad}{}", " ".repeat(w)))],
                    md_spans(spans, base),
                ));
            }
            md::Block::Code { text, .. } => {
                let st = Style::default().fg(CODE_FG).bg(CODE_BG);
                for l in text.split('\n') {
                    // A trailing space keeps empty code lines visible as a bar.
                    out.push((vec![Span::styled(" ", st)], vec![Span::styled(" ", st)], vec![Span::styled(format!("{l} "), st)]));
                }
            }
        }
    }
    if out.is_empty() {
        out.push((vec![], vec![], vec![]));
    }
    out
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").to_string()
}

/// Greedy word-wrap of styled spans to `width` columns. Newlines in the text force breaks;
/// words longer than `width` are split.
pub fn wrap_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Vec<Span<'static>>> {
    let width = width.max(1);
    let mut lines: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut used = 0usize;

    let push = |lines: &mut Vec<Vec<Span<'static>>>, s: String, st: ratatui::style::Style| {
        let cur = lines.last_mut().unwrap();
        match cur.last_mut() {
            Some(last) if last.style == st => last.content.to_mut().push_str(&s),
            _ => cur.push(Span::styled(s, st)),
        }
    };

    // Leading spaces are kept at the start of a paragraph (tables, indented help) and
    // dropped only at the start of a wrapped continuation line.
    let mut wrapped = false;
    for span in spans {
        let st = span.style;
        for (pi, para) in span.content.split('\n').enumerate() {
            if pi > 0 {
                lines.push(Vec::new());
                used = 0;
                wrapped = false;
            }
            for tok in para.split_inclusive(' ') {
                let tw = tok.width();
                let tw_trim = tok.trim_end().width();
                if used + tw_trim > width && used > 0 {
                    lines.push(Vec::new());
                    used = 0;
                    wrapped = true;
                }
                if tw_trim > width {
                    // Hard-split a long word.
                    let mut piece = String::new();
                    for c in tok.chars() {
                        let cw = c.width().unwrap_or(0);
                        if used + cw > width {
                            push(&mut lines, std::mem::take(&mut piece), st);
                            lines.push(Vec::new());
                            used = 0;
                        }
                        piece.push(c);
                        used += cw;
                    }
                    push(&mut lines, piece, st);
                } else {
                    let t = if used == 0 && wrapped { tok.trim_start() } else { tok };
                    used += if used == 0 { t.width() } else { tw };
                    push(&mut lines, t.to_string(), st);
                }
            }
        }
    }
    // Drop the trailing space a break leaves behind.
    let n = lines.len();
    for l in lines.iter_mut().take(n.saturating_sub(1)) {
        if let Some(last) = l.last_mut() {
            let t = last.content.trim_end().to_string();
            last.content = t.into();
        }
    }
    lines
}

/// Plain text of a rendered line.
#[cfg(test)]
pub fn plain(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainshadow_core::{BufferId, MsgId, Reaction};

    fn line(nick: &str, text: &str, kind: LineKind) -> ChatLine {
        ChatLine {
            id: Some(MsgId([0xab; 32])),
            buffer: BufferId::Status,
            from: None,
            nick: nick.into(),
            ts_ms: (14 * 3600 + 2 * 60) * 1000,
            kind,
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

    #[test]
    fn time_and_cells() {
        assert_eq!(fmt_time(0, 0, TIME_FMT), "00:00");
        assert_eq!(fmt_time((14 * 3600 + 2 * 60) * 1000, 0, TIME_FMT), "14:02");
        assert_eq!(fmt_time(0, -3600, TIME_FMT), "23:00");
        assert_eq!(nick_cell("bob", NICK_W), "         bob");
        assert_eq!(nick_cell("averyverylongnick", NICK_W), "averyverylo+");
        assert_eq!(nick_cell("averyverylongnick", NICK_W).width(), NICK_W);
        assert_eq!(nick_cell("bob", 6), "   bob");
        assert_eq!(fmt_time((14 * 3600 + 2 * 60 + 9) * 1000, 0, "%H:%M:%S"), "14:02:09");
        assert_eq!(fmt_time(0, 0, "%J nope"), "00:00");
        assert_eq!(truncate("hello world", 6), "hello…");
        assert_eq!(nick_color("Alice"), nick_color("alice"));
    }

    #[test]
    fn today_shows_the_time_and_earlier_days_the_date() {
        // 2026-12-27 14:02 UTC; in UTC−8 that's 06:02 the same day.
        let now = 1_798_380_120_000;
        assert_eq!(day_start_ms(now, 0), 1_798_329_600_000);
        assert_eq!(day_start_ms(now, -8 * 3600), 1_798_358_400_000);
        let today = day_start_ms(now, 0);
        let ctx = LineCtx { old_fmt: Some(OLD_TIME_FMT), today_ms: today, ..Default::default() };
        assert_eq!(ctx.time_w(), "Dec 27 14:02 ".len());
        assert_eq!(ctx.stamp(now), "       14:02", "today: the time, right-aligned");
        assert_eq!(ctx.stamp(now - 86_400_000), "Dec 26 14:02");
        // A day's chat alone keeps the narrow column.
        let narrow = LineCtx { today_ms: today, ..Default::default() };
        assert_eq!(narrow.time_w(), 6);
        assert_eq!(narrow.stamp(now), "14:02");
    }

    #[test]
    fn privmsg_layout() {
        let l = line("alice", "hello", LineKind::Privmsg);
        let out = format_line(&l, &LineCtx { show_ids: true, ..Default::default() }, 80);
        assert_eq!(out.len(), 1);
        let p = plain(&out[0]);
        assert!(p.starts_with("14:02        alice │ hello   "), "{p}");
        assert!(p.ends_with(" ababab"), "{p}");
        assert_eq!(p.width(), 80);
        let out = format_line(&l, &LineCtx::default(), 80);
        assert_eq!(plain(&out[0]), "14:02        alice │ hello");
    }

    #[test]
    fn action_notice_reply_extras() {
        let out = format_line(&line("carol", "breaches", LineKind::Action), &LineCtx::default(), 80);
        assert_eq!(plain(&out[0]), "14:02            * │ carol breaches");

        let out = format_line(&line("-->", "dave joined #general", LineKind::Notice), &LineCtx::default(), 80);
        assert_eq!(plain(&out[0]), "14:02          --> │ dave joined #general");

        let mut l = line("bob", "yes", LineKind::Privmsg);
        l.reply_to = Some(MsgId([1; 32]));
        l.reply_count = 2;
        l.edited = true;
        l.reactions = vec![Reaction { emoji: "+1".into(), nicks: vec!["a".into(), "b".into()] }];
        let ctx = LineCtx { parent: Some(("alice", "is the slot stale?\nsecond line")), ..Default::default() };
        let out = format_line(&l, &ctx, 80);
        assert_eq!(out.len(), 2);
        assert_eq!(plain(&out[0]).trim_end(), "                   │ ↳ alice: is the slot stale?");
        assert_eq!(plain(&out[1]), "14:02          bob │ yes (edited) [+1\u{a0}2]");
        // The thread under it, as a sentence (where the caller knows the thread).
        let ctx = LineCtx { thread: Some(&ThreadHint::default()), no_quote: true, ..Default::default() };
        assert_eq!(plain(&format_line(&l, &ctx, 80)[1]), "                   │ ↳ 2 replies");
        let hint = ThreadHint { repliers: vec!["ruffles".into(), "granny".into()], new: 1, following: true };
        let ctx = LineCtx { thread: Some(&hint), no_quote: true, ..Default::default() };
        let out = format_line(&l, &ctx, 80);
        assert_eq!(plain(&out[1]), "                   │ ↳ 2 replies · ruffles, granny · 1 new · following");
        let new = out[1].spans.iter().find(|s| s.content == " · 1 new").unwrap();
        assert_eq!(new.style.fg, Some(theme::accent()));
        // Narrow: the names give way, the count and "new" stay.
        let out = format_line(&l, &ctx, ctx.prefix_w() + 30);
        assert_eq!(plain(&out[1]).trim(), "│ ↳ 2 replies · 1 new · following");
        // A reaction wraps whole, never between its emoji and count.
        let mut l = line("bob", "upload test?", LineKind::Privmsg);
        l.reactions = vec![Reaction { emoji: "❤\u{fe0f}".into(), nicks: vec!["a".into()] }];
        let ctx = LineCtx::default();
        let out = format_line(&l, &ctx, ctx.prefix_w() + 17);
        let p: Vec<String> = out.iter().map(plain).collect();
        assert_eq!(p[1].trim(), "│ [❤\u{fe0f}\u{a0}1]", "{p:?}");
    }

    #[test]
    fn reply_button_in_gutter() {
        let l = line("bob", "hello", LineKind::Privmsg);
        let ctx = LineCtx { reply_btn: true, show_ids: true, ..Default::default() };
        let p = plain(&format_line(&l, &ctx, 80)[0]);
        assert!(p.ends_with(" ababab [reply]"), "{p:?}");
        assert_eq!(p.width(), 80);
        // notices have no button, and no msgid means no gutter at all
        let p = plain(&format_line(&line("--", "joined", LineKind::Notice), &ctx, 80)[0]);
        assert!(p.ends_with(" ababab"), "{p:?}");
        let mut n = line("--", "joined", LineKind::Notice);
        n.id = None;
        assert_eq!(plain(&format_line(&n, &ctx, 80)[0]).trim_end(), "14:02           -- │ joined");
    }

    #[test]
    fn pending_and_failed_lines() {
        let l = line("alice", "hello", LineKind::Privmsg);
        let out = format_line(&l, &LineCtx { pending: true, ..Default::default() }, 80);
        assert_eq!(plain(&out[0]), "14:02        alice │ ◷ hello  (queued)");
        assert_eq!(out[0].spans[3].style.fg, Some(theme::rain()));
        let out = format_line(&l, &LineCtx { failed: Some("server refused"), ..Default::default() }, 80);
        assert_eq!(plain(&out[0]), "14:02        alice │ ✗ hello  (not sent: server refused · /retry or /discard)");
        assert_eq!(out[0].spans[3].style.fg, Some(theme::danger()));
    }

    #[test]
    fn wraps_under_text_column() {
        let l = line("alice", "one two three four five six seven", LineKind::Privmsg);
        let ctx = LineCtx::default();
        let out = format_line(&l, &ctx, ctx.prefix_w() + 10);
        let p: Vec<String> = out.iter().map(plain).collect();
        assert_eq!(p[0], "14:02        alice │ one two");
        assert_eq!(p[1], "                   │ three four");
        assert!(p.iter().skip(1).all(|s| s.starts_with(&" ".repeat(6 + NICK_W))));
        // long word is split
        let w = wrap_spans(vec![Span::raw("abcdefghijkl")], 5);
        assert_eq!(w.len(), 3);
    }

    /// Review L2: bidi overrides and zero-width characters from remote strings never
    /// reach the screen; emoji ZWJ sequences survive.
    #[test]
    fn strips_bidi_and_invisible_characters() {
        let mut l = line("e\u{202E}vil", "pay \u{202E}dlrow\u{200B} now\u{2066}", LineKind::Privmsg);
        l.reactions = vec![Reaction { emoji: "\u{202E}🧑\u{200D}🔬".into(), nicks: vec!["a".into()] }];
        let ctx = LineCtx::default();
        let out: String = format_line(&l, &ctx, 100).iter().map(plain).collect();
        for bad in ['\u{202E}', '\u{200B}', '\u{2066}'] {
            assert!(!out.contains(bad), "{out:?}");
        }
        assert!(out.contains("evil"), "{out:?}");
        assert!(out.contains("pay dlrow now"), "{out:?}");
        assert!(out.contains("🧑\u{200D}🔬"), "{out:?}");
    }

    /// Runs leave the nick column blank; a mention lights the nick word, not the line.
    #[test]
    fn runs_and_mention_words() {
        let l = line("alice", "hello", LineKind::Privmsg);
        let ctx = LineCtx { run: true, ..Default::default() };
        assert_eq!(plain(&format_line(&l, &ctx, 80)[0]), "14:02              │ hello");
        let mut l = line("bob", "tahlequah, orcas and TAHLEQUAH_x but Tahlequah!", LineKind::Privmsg);
        l.mentions_me = true;
        let words = vec!["tahlequah".to_string()];
        let ctx = LineCtx { me_words: &words, ..Default::default() };
        let out = &format_line(&l, &ctx, 80)[0];
        let lit: Vec<&str> = out.spans.iter().filter(|s| s.style.fg == Some(theme::accent()) && s.style.add_modifier.contains(Modifier::BOLD)).map(|s| s.content.as_ref()).collect();
        assert_eq!(lit, ["tahlequah", "Tahlequah"], "{out:?}");
        // the body otherwise keeps its normal colour; the column rule is in the accent
        assert!(out.spans.iter().any(|s| s.content == " │ " && s.style.fg == Some(theme::accent())));
        assert!(out.spans.iter().any(|s| s.content == ", orcas and TAHLEQUAH_x but " && s.style.fg.is_none()));
    }

    #[test]
    fn highlights_come_from_the_core_flag() {
        let mut l = line("bob", "hey you", LineKind::Privmsg);
        assert!(!is_highlighted(&l));
        l.mentions_me = true;
        assert!(is_highlighted(&l));
        l.buffer = BufferId::Query { network: rainshadow_core::NetworkId([0; 16]), peer: rainshadow_core::MemberId([0; 16]) };
        assert!(!is_highlighted(&l), "queries count as mentions but aren't drawn highlighted");
    }

    #[test]
    fn markdown_is_formatted() {
        let ctx = LineCtx::default();
        let out = format_line(&line("alice", "a **bold** and `code` move", LineKind::Privmsg), &ctx, 80);
        assert_eq!(plain(&out[0]), "14:02        alice │ a bold and code move");
        let bold = out[0].spans.iter().find(|s| s.content == "bold").unwrap();
        assert!(bold.style.add_modifier.contains(Modifier::BOLD));
        let code = out[0].spans.iter().find(|s| s.content == "code").unwrap();
        assert_eq!(code.style.bg, Some(CODE_BG));

        // blocks: list items, quotes and code each get their own rows and prefixes
        let l = line("bob", "steps:\n- one\n- two\n> quoted\n```\nls -la\n```", LineKind::Privmsg);
        let p: Vec<String> = format_line(&l, &ctx, 80).iter().map(plain).collect();
        assert_eq!(p[0], "14:02          bob │ steps:");
        assert_eq!(p[1], "                   │ • one");
        assert_eq!(p[2], "                   │ • two");
        assert_eq!(p[3], "                   │ ▎ quoted");
        assert_eq!(p[4], "                   │  ls -la ");

        // a wrapped list item hangs under its text
        let l = line("bob", "- one two three four", LineKind::Privmsg);
        let p: Vec<String> = format_line(&l, &ctx, ctx.prefix_w() + 10).iter().map(plain).collect();
        assert_eq!(p[0], "14:02          bob │ • one two");
        assert_eq!(p[1], "                   │   three");

        // link text never hides its target
        let l = line("eve", "[bank](https://evil.example)", LineKind::Privmsg);
        assert_eq!(plain(&format_line(&l, &ctx, 80)[0]), "14:02          eve │ bank (https://evil.example)");

        // notices are verbatim
        let l = line("--", "usage: /join #chan [secret] **x**", LineKind::Notice);
        assert!(plain(&format_line(&l, &ctx, 80)[0]).ends_with("**x**"));
        // reply quotes are plain text
        let mut r = line("bob", "yes", LineKind::Privmsg);
        r.reply_to = Some(MsgId([1; 32]));
        let ctx = LineCtx { parent: Some(("alice", "is **this** ok?")), ..Default::default() };
        assert!(plain(&format_line(&r, &ctx, 80)[0]).contains("alice: is this ok?"));
    }

    #[test]
    fn configurable_columns_and_search_tag() {
        let l = line("alice", "hello", LineKind::Privmsg);
        let ctx = LineCtx { time_fmt: "%H:%M:%S", nick_w: 6, tag: Some("#general"), ..Default::default() };
        assert_eq!(plain(&format_line(&l, &ctx, 80)[0]), "14:02:00  alice │ [#general] hello");
    }
}
