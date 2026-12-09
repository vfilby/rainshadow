//! Turning [`ChatLine`]s into wrapped, styled terminal lines, IRC style:
//!
//! ```text
//! 14:02        alice │ anyone seen the GroupInfo slot go stale?  ·3fa9c1
//!                    │ ↳ alice: anyone seen the GroupInfo…
//! 14:03          bob │ yes, see #ops  [2 replies]  ·77b0e2
//! 14:03            * │ carol caws approvingly
//! 14:04          --> │ dave joined #general
//! ```
//! Pure functions only; rendering tests live in `ui`.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use rookery_core::{ChatLine, LineKind};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Width of the right-aligned nick column.
pub const NICK_W: usize = 12;
/// `HH:MM ` + nick column + ` │ `.
pub const PREFIX_W: usize = 6 + NICK_W + 3;
/// Hex chars of the msgid shown for `/reply` etc.
pub const ID_CHARS: usize = 6;

const PALETTE: [Color; 12] = [
    Color::Cyan,
    Color::Green,
    Color::Yellow,
    Color::Magenta,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::Indexed(208),
    Color::Indexed(141),
];

/// Stable per-nick colour (FNV-1a over the lowercase nick).
/// Remote strings (nicks, text, topics, reactions, network names) as safe to draw:
/// no control characters and no bidi/zero-width tricks (security review L2). Ratatui
/// already drops control characters; this also drops the invisible reordering ones.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| (*c == '\n' || !c.is_control()) && !rookery_core::is_format_char(*c))
        .collect()
}

pub fn nick_color(nick: &str) -> Color {
    let mut h: u32 = 0x811c9dc5;
    for b in nick.to_lowercase().bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    PALETTE[(h as usize) % PALETTE.len()]
}

/// `HH:MM` for a ms timestamp in a timezone `offset_secs` east of UTC.
pub fn hhmm(ts_ms: u64, offset_secs: i32) -> String {
    let secs = (ts_ms / 1000) as i64 + offset_secs as i64;
    let day = secs.rem_euclid(86_400);
    format!("{:02}:{:02}", day / 3600, (day % 3600) / 60)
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

/// Fit a nick into the nick column (weechat-style `+` when truncated), right-aligned.
pub fn nick_cell(nick: &str) -> String {
    let n = if nick.width() > NICK_W {
        let mut s = String::new();
        let mut used = 0;
        for c in nick.chars() {
            let cw = c.width().unwrap_or(0);
            if used + cw + 1 > NICK_W {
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
    format!("{}{}", " ".repeat(NICK_W.saturating_sub(n.width())), n)
}

/// Does `text` mention `nick` as a word (case-insensitive)?
pub fn is_highlight(text: &str, nick: &str) -> bool {
    if nick.is_empty() {
        return false;
    }
    let t = text.to_lowercase();
    let n = nick.to_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut start = 0;
    while let Some(i) = t[start..].find(&n) {
        let at = start + i;
        let before = t[..at].chars().next_back();
        let after = t[at + n.len()..].chars().next();
        if !word(before) && !word(after) {
            return true;
        }
        start = at + n.len();
    }
    false
}

/// How to render one line.
#[derive(Clone, Debug, Default)]
pub struct LineCtx<'a> {
    /// Show the dimmed msgid suffix.
    pub show_ids: bool,
    /// UTC offset for timestamps.
    pub tz_offset_secs: i32,
    /// My nick in this network, for highlights.
    pub my_nick: Option<&'a str>,
    /// Parent `(nick, text)` if this line is a reply and the parent is known.
    pub parent: Option<(&'a str, &'a str)>,
    /// Client-side error line (red).
    pub error: bool,
    /// Hide the `↳` quote (used inside the thread view, where context is obvious).
    pub no_quote: bool,
}

/// Format one chat line into display lines that fit `width` columns.
pub fn format_line(l: &ChatLine, ctx: &LineCtx<'_>, width: usize) -> Vec<Line<'static>> {
    // Right-hand msgid column (` 3fa9c1`), only if there is room for it.
    let id_col = if ctx.show_ids && width >= PREFIX_W + 30 { ID_CHARS + 1 } else { 0 };
    let text_w = width.saturating_sub(PREFIX_W + id_col).max(10);
    let dim = Style::default().fg(Color::DarkGray);
    let sep = Span::styled(" │ ", dim);
    let time = Span::styled(format!("{} ", hhmm(l.ts_ms, ctx.tz_offset_secs)), dim);
    let mut out = Vec::new();

    // ↳ quote of the parent, above the reply.
    if let (Some(_), Some((pnick, ptext)), false) = (l.reply_to, ctx.parent, ctx.no_quote) {
        let pnick = clean(pnick);
        let pnick = pnick.as_str();
        let q = truncate(&clean(&first_line(ptext)), text_w.saturating_sub(pnick.width() + 4));
        out.push(Line::from(vec![
            Span::raw(" ".repeat(6 + NICK_W)),
            sep.clone(),
            Span::styled("↳ ", dim),
            Span::styled(format!("{pnick}: "), Style::default().fg(nick_color(pnick))),
            Span::styled(q, dim.add_modifier(Modifier::ITALIC)),
        ]));
    } else if l.reply_to.is_some() && ctx.parent.is_none() && !ctx.no_quote {
        out.push(Line::from(vec![
            Span::raw(" ".repeat(6 + NICK_W)),
            sep.clone(),
            Span::styled("↳ (earlier message)", dim.add_modifier(Modifier::ITALIC)),
        ]));
    }

    let highlight = !l.mine
        && l.kind != LineKind::Notice
        && ctx.my_nick.is_some_and(|n| is_highlight(&l.text, n));

    let nick = clean(&l.nick);
    let text = clean(&l.text);
    // Nick column and the body spans.
    let (nick_span, mut body): (Span<'static>, Vec<Span<'static>>) = match l.kind {
        LineKind::Privmsg => {
            let mut st = Style::default().fg(nick_color(&nick));
            if l.mine {
                st = st.add_modifier(Modifier::BOLD);
            }
            if highlight {
                st = Style::default().fg(Color::Black).bg(Color::Yellow);
            }
            let body_st = if ctx.error {
                Style::default().fg(Color::Red)
            } else if highlight {
                Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            (Span::styled(nick_cell(&nick), st), vec![Span::styled(text.clone(), body_st)])
        }
        LineKind::Action => (
            Span::styled(nick_cell("*"), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
            vec![
                Span::styled(format!("{nick} "), Style::default().fg(nick_color(&nick))),
                Span::styled(
                    text.clone(),
                    if highlight {
                        Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().add_modifier(Modifier::ITALIC)
                    },
                ),
            ],
        ),
        LineKind::Notice => {
            let marker = if nick.is_empty() { "--" } else { nick.as_str() };
            let (mst, bst) = if ctx.error {
                (Style::default().fg(Color::Red).add_modifier(Modifier::BOLD), Style::default().fg(Color::Red))
            } else {
                let c = match marker {
                    "-->" => Color::LightGreen,
                    "<--" => Color::LightRed,
                    _ => Color::Cyan,
                };
                (Style::default().fg(c), Style::default().fg(Color::Gray))
            };
            (Span::styled(nick_cell(marker), mst), vec![Span::styled(text.clone(), bst)])
        }
    };

    if l.edited {
        body.push(Span::styled(" (edited)", dim));
    }
    for r in &l.reactions {
        body.push(Span::styled(
            format!(" [{} {}]", clean(&r.emoji), r.nicks.len()),
            Style::default().fg(Color::LightMagenta),
        ));
    }
    if l.reply_count > 0 {
        let s = if l.reply_count == 1 { "reply" } else { "replies" };
        body.push(Span::styled(
            format!("  [{} {s}]", l.reply_count),
            Style::default().fg(Color::Yellow),
        ));
    }
    for (i, chunk) in wrap_spans(body, text_w).into_iter().enumerate() {
        let mut spans = if i == 0 {
            vec![time.clone(), nick_span.clone(), sep.clone()]
        } else {
            vec![Span::raw(" ".repeat(6 + NICK_W)), sep.clone()]
        };
        let used: usize = chunk.iter().map(|s| s.content.width()).sum();
        spans.extend(chunk);
        if i == 0 && id_col > 0
            && let Some(id) = l.id {
                spans.push(Span::raw(" ".repeat(text_w.saturating_sub(used))));
                spans.push(Span::styled(format!(" {}", &id.to_hex()[..ID_CHARS]), dim));
            }
        out.push(Line::from(spans));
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

    for span in spans {
        let st = span.style;
        for (pi, para) in span.content.split('\n').enumerate() {
            if pi > 0 {
                lines.push(Vec::new());
                used = 0;
            }
            for tok in para.split_inclusive(' ') {
                let tw = tok.width();
                let tw_trim = tok.trim_end().width();
                if used + tw_trim > width && used > 0 {
                    lines.push(Vec::new());
                    used = 0;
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
                    let t = if used == 0 { tok.trim_start() } else { tok };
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
    use rookery_core::{BufferId, MsgId, Reaction};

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
        }
    }

    #[test]
    fn time_and_cells() {
        assert_eq!(hhmm(0, 0), "00:00");
        assert_eq!(hhmm((14 * 3600 + 2 * 60) * 1000, 0), "14:02");
        assert_eq!(hhmm(0, -3600), "23:00");
        assert_eq!(nick_cell("bob"), "         bob");
        assert_eq!(nick_cell("averyverylongnick"), "averyverylo+");
        assert_eq!(nick_cell("averyverylongnick").width(), NICK_W);
        assert_eq!(truncate("hello world", 6), "hello…");
        assert_eq!(nick_color("Alice"), nick_color("alice"));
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
        let out = format_line(&line("carol", "caws", LineKind::Action), &LineCtx::default(), 80);
        assert_eq!(plain(&out[0]), "14:02            * │ carol caws");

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
        assert_eq!(plain(&out[1]), "14:02          bob │ yes (edited) [+1 2]  [2 replies]");
    }

    #[test]
    fn wraps_under_text_column() {
        let l = line("alice", "one two three four five six seven", LineKind::Privmsg);
        let out = format_line(&l, &LineCtx::default(), PREFIX_W + 10);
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
        l.reactions = vec![Reaction { emoji: "\u{202E}🐦\u{200D}⬛".into(), nicks: vec!["a".into()] }];
        let ctx = LineCtx::default();
        let out: String = format_line(&l, &ctx, 100).iter().map(plain).collect();
        for bad in ['\u{202E}', '\u{200B}', '\u{2066}'] {
            assert!(!out.contains(bad), "{out:?}");
        }
        assert!(out.contains("evil"), "{out:?}");
        assert!(out.contains("pay dlrow now"), "{out:?}");
        assert!(out.contains("🐦\u{200D}⬛"), "{out:?}");
    }

    #[test]
    fn highlights() {
        assert!(is_highlight("hey huginn, look", "huginn"));
        assert!(is_highlight("HUGINN!", "huginn"));
        assert!(!is_highlight("huginnson", "huginn"));
        assert!(!is_highlight("anything", ""));
    }
}
