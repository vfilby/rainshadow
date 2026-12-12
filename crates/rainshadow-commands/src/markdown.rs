//! Chat markdown, shared by both clients (the desktop app's `src/lib/markdown.ts` is a port,
//! checked against fixtures generated from this file).
//!
//! Line-oriented, like chat: every input line is its own block, so line breaks the user typed
//! stay where they are. Blocks: paragraphs, `#`–`###` headings, `> ` quotes, `- `/`* `/`+ `
//! and `1.`/`1)` list items, and fenced ```` ``` ```` code (an unclosed fence stays literal).
//! Inline: `**bold**`, `*italic*`/`_italic_`, `***both***`, `~~strike~~`, `` `code` ``,
//! `[text](https://…)` and bare `http(s)://` links, `\` escapes. `_` only works on word
//! boundaries, so `snake_case_names` stay as typed.
//!
//! Pure, no I/O. Links are data: clients show them, they never open or fetch them.

use serde::Serialize;

/// A run of text with one style.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Span {
    pub text: String,
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub strike: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub code: bool,
    /// Link target (`http`/`https` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Para { spans: Vec<Span> },
    Heading { level: u8, spans: Vec<Span> },
    Quote { spans: Vec<Span> },
    /// `indent` = nesting level (two leading spaces each, at most 4).
    Bullet { indent: u8, spans: Vec<Span> },
    Ordered { indent: u8, marker: String, spans: Vec<Span> },
    Code {
        #[serde(skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        text: String,
    },
}

impl Block {
    /// The inline spans (none for code blocks).
    pub fn spans(&self) -> &[Span] {
        match self {
            Block::Para { spans }
            | Block::Heading { spans, .. }
            | Block::Quote { spans }
            | Block::Bullet { spans, .. }
            | Block::Ordered { spans, .. } => spans,
            Block::Code { .. } => &[],
        }
    }
}

/// Parse a message into blocks.
pub fn parse(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim_start_matches([' ', '\t']);
        if let Some(rest) = t.strip_prefix("```") {
            // One line: ```code```
            if rest.len() > 3 && rest.ends_with("```") {
                out.push(Block::Code { lang: None, text: rest[..rest.len() - 3].to_string() });
                i += 1;
                continue;
            }
            if let Some(end) = (i + 1..lines.len()).find(|&j| lines[j].trim_start_matches([' ', '\t']).starts_with("```")) {
                let info = rest.trim();
                let is_lang = !info.is_empty()
                    && info.chars().all(|c| c.is_alphanumeric() || matches!(c, '+' | '-' | '#' | '.' | '_'));
                let mut body: Vec<&str> = Vec::new();
                if !info.is_empty() && !is_lang {
                    body.push(rest);
                }
                body.extend(&lines[i + 1..end]);
                out.push(Block::Code { lang: is_lang.then(|| info.to_string()), text: body.join("\n") });
                i = end + 1;
                continue;
            }
            // Unclosed fence: literal.
        }
        out.push(block_line(line, t));
        i += 1;
    }
    out
}

/// One non-code line.
fn block_line(line: &str, t: &str) -> Block {
    let lead: usize = line[..line.len() - t.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
    let indent = (lead / 2).min(4) as u8;
    let hashes = t.chars().take_while(|&c| c == '#').count();
    if (1..=3).contains(&hashes)
        && let Some(rest) = t[hashes..].strip_prefix(' ')
        && !rest.trim().is_empty()
    {
        return Block::Heading { level: hashes as u8, spans: inline(rest.trim()) };
    }
    if t == ">" {
        return Block::Quote { spans: vec![] };
    }
    if let Some(rest) = t.strip_prefix("> ") {
        return Block::Quote { spans: inline(rest) };
    }
    for m in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(m)
            && !rest.trim().is_empty()
        {
            return Block::Bullet { indent, spans: inline(rest.trim_start()) };
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let after = &t[digits..];
        for d in ['.', ')'] {
            if let Some(rest) = after.strip_prefix(d).and_then(|r| r.strip_prefix(' '))
                && !rest.trim().is_empty()
            {
                return Block::Ordered { indent, marker: t[..digits + 1].to_string(), spans: inline(rest.trim_start()) };
            }
        }
    }
    Block::Para { spans: inline(line) }
}

#[derive(Clone, Copy, Default)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
}

/// Parse inline markup.
pub fn inline(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    inline_into(&chars, Style::default(), None, &mut out);
    out
}

fn push(out: &mut Vec<Span>, span: Span) {
    if span.text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && (last.bold, last.italic, last.strike, last.code, &last.link)
            == (span.bold, span.italic, span.strike, span.code, &span.link)
    {
        last.text.push_str(&span.text);
        return;
    }
    out.push(span);
}

fn styled(text: String, st: Style, link: Option<&str>) -> Span {
    Span { text, bold: st.bold, italic: st.italic, strike: st.strike, code: false, link: link.map(str::to_string) }
}

fn run_len(c: &[char], i: usize, ch: char) -> usize {
    c[i..].iter().take_while(|&&x| x == ch).count()
}

/// End (exclusive) of the code span opened by the backtick run at `i`, if it closes.
fn code_end(c: &[char], i: usize) -> Option<(usize, usize)> {
    let r = run_len(c, i, '`');
    let mut j = i + r;
    while j < c.len() {
        if c[j] == '`' {
            let r2 = run_len(c, j, '`');
            if r2 == r {
                return Some((j, r));
            }
            j += r2;
        } else {
            j += 1;
        }
    }
    None
}

fn is_url_start(c: &[char], i: usize) -> bool {
    let rest: String = c[i..c.len().min(i + 8)].iter().collect();
    (rest.starts_with("http://") || rest.starts_with("https://")) && (i == 0 || !c[i - 1].is_alphanumeric())
}

/// End (exclusive) of a bare URL starting at `i`.
fn url_end(c: &[char], i: usize) -> usize {
    let mut j = i;
    while j < c.len() && !c[j].is_whitespace() && !matches!(c[j], '<' | '>' | '"' | '`') {
        j += 1;
    }
    // Sentence punctuation after a link isn't part of it; `)` only if unbalanced. The
    // parentheses are counted once: stripping only ever removes a trailing `)`, so the
    // counts stay exact without rescanning (linear in the URL's length, not quadratic).
    let opens = c[i..j].iter().filter(|&&x| x == '(').count();
    let mut closes = c[i..j].iter().filter(|&&x| x == ')').count();
    while j > i {
        let last = c[j - 1];
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '~') {
            j -= 1;
        } else if last == ')' && closes > opens {
            j -= 1;
            closes -= 1;
        } else {
            break;
        }
    }
    j
}

/// The closing delimiter for an opener of `len` × `ch` whose content starts at `from`.
fn find_close(c: &[char], from: usize, ch: char, len: usize) -> Option<usize> {
    let mut j = from;
    while j < c.len() {
        match c[j] {
            '\\' => j += 2,
            '`' => match code_end(c, j) {
                Some((e, r)) => j = e + r,
                None => j += run_len(c, j, '`'),
            },
            x if x == ch => {
                let r = run_len(c, j, ch);
                if r == len
                    && j > from
                    && !c[j - 1].is_whitespace()
                    && (ch != '_' || j + r >= c.len() || !c[j + r].is_alphanumeric())
                {
                    return Some(j);
                }
                j += r;
            }
            _ => j += 1,
        }
    }
    None
}

fn inline_into(c: &[char], st: Style, link: Option<&str>, out: &mut Vec<Span>) {
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Span>| {
        if !buf.is_empty() {
            push(out, styled(std::mem::take(buf), st, link));
        }
    };
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() && c[i + 1].is_ascii_punctuation() {
            buf.push(c[i + 1]);
            i += 2;
            continue;
        }
        if ch == '`' {
            let r = run_len(c, i, '`');
            match code_end(c, i) {
                Some((e, _)) if e > i + r => {
                    flush(&mut buf, out);
                    let mut code: String = c[i + r..e].iter().collect();
                    if code.len() > 2 && code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
                        code = code[1..code.len() - 1].to_string();
                    }
                    push(out, Span { code: true, ..styled(code, st, link) });
                    i = e + r;
                }
                _ => {
                    buf.extend(&c[i..i + r]);
                    i += r;
                }
            }
            continue;
        }
        if link.is_none() && ch == '[' && let Some((label, url, end)) = md_link(c, i) {
            flush(&mut buf, out);
            inline_into(&c[i + 1..label], st, Some(&url), out);
            i = end;
            continue;
        }
        if link.is_none() && ch == 'h' && is_url_start(c, i) {
            let e = url_end(c, i);
            let url: String = c[i..e].iter().collect();
            if url.len() > "https://".len() {
                flush(&mut buf, out);
                push(out, styled(url.clone(), st, Some(&url)));
                i = e;
                continue;
            }
        }
        if matches!(ch, '*' | '_' | '~') {
            let r = run_len(c, i, ch);
            let ok_len = if ch == '~' { r == 2 } else { r <= 3 };
            let opens = ok_len
                && i + r < c.len()
                && !c[i + r].is_whitespace()
                && (ch != '_' || i == 0 || !c[i - 1].is_alphanumeric());
            if opens && let Some(j) = find_close(c, i + r, ch, r) {
                flush(&mut buf, out);
                let mut inner = st;
                match (ch, r) {
                    ('~', _) => inner.strike = true,
                    (_, 1) => inner.italic = true,
                    (_, 2) => inner.bold = true,
                    _ => {
                        inner.bold = true;
                        inner.italic = true;
                    }
                }
                inline_into(&c[i + r..j], inner, link, out);
                i = j + r;
                continue;
            }
            buf.extend(&c[i..i + r]);
            i += r;
            continue;
        }
        buf.push(ch);
        i += 1;
    }
    flush(&mut buf, out);
}

/// `[label](http…)` at `i`: (end of label, url, end of the whole link).
fn md_link(c: &[char], i: usize) -> Option<(usize, String, usize)> {
    let close = (i + 1..c.len()).find(|&k| c[k] == ']')?;
    if close == i + 1 || c.get(close + 1) != Some(&'(') {
        return None;
    }
    let start = close + 2;
    let end = (start..c.len()).find(|&k| c[k] == ')' || c[k].is_whitespace())?;
    if c[end] != ')' || !is_url_start(c, start) {
        return None;
    }
    let url: String = c[start..end].iter().collect();
    Some((close, url, end + 1))
}

/// Text with the markup removed (reply quotes, notifications, the TUI's mention flash).
pub fn plain(text: &str) -> String {
    parse(text)
        .iter()
        .map(|b| {
            let s: String = b.spans().iter().map(|s| s.text.as_str()).collect();
            match b {
                Block::Code { text, .. } => text.clone(),
                Block::Quote { .. } => format!("> {s}"),
                Block::Bullet { .. } => format!("• {s}"),
                Block::Ordered { marker, .. } => format!("{marker} {s}"),
                _ => s,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(text: &str) -> Span {
        Span { text: text.into(), ..Default::default() }
    }

    fn spans(s: &str) -> Vec<Span> {
        inline(s)
    }

    #[test]
    fn plain_text_is_one_span() {
        assert_eq!(spans("hello pod"), vec![t("hello pod")]);
        assert_eq!(parse("hello"), vec![Block::Para { spans: vec![t("hello")] }]);
        assert_eq!(parse(""), vec![Block::Para { spans: vec![] }]);
    }

    #[test]
    fn emphasis() {
        assert_eq!(
            spans("a **b** c"),
            vec![t("a "), Span { bold: true, ..t("b") }, t(" c")]
        );
        assert_eq!(spans("*i* _j_"), vec![
            Span { italic: true, ..t("i") },
            t(" "),
            Span { italic: true, ..t("j") },
        ]);
        assert_eq!(spans("***x***"), vec![Span { bold: true, italic: true, ..t("x") }]);
        assert_eq!(spans("~~gone~~"), vec![Span { strike: true, ..t("gone") }]);
        // nesting
        assert_eq!(spans("*a **b** c*"), vec![
            Span { italic: true, ..t("a ") },
            Span { italic: true, bold: true, ..t("b") },
            Span { italic: true, ..t(" c") },
        ]);
    }

    #[test]
    fn literal_cases() {
        for s in [
            "snake_case_name",
            "2 * 3 * 4",
            "**unclosed",
            "a ** b ** c",
            "~5 min",
            "~single~",
            "* not closed",
            "_ x _",
            "file_*.rs",
        ] {
            assert_eq!(spans(s), vec![t(s)], "{s}");
        }
        assert_eq!(spans(r"\*not\* italic"), vec![t("*not* italic")]);
        assert_eq!(spans(r"C:\path"), vec![t(r"C:\path")]);
    }

    #[test]
    fn code_spans_are_literal() {
        assert_eq!(spans("run `cargo *test*` now"), vec![
            t("run "),
            Span { code: true, ..t("cargo *test*") },
            t(" now"),
        ]);
        assert_eq!(spans("`` a ` b ``"), vec![Span { code: true, ..t("a ` b") }]);
        assert_eq!(spans("a ` b"), vec![t("a ` b")]);
        // a closer inside code doesn't close emphasis
        assert_eq!(spans("*a `*` b*"), vec![
            Span { italic: true, ..t("a ") },
            Span { italic: true, code: true, ..t("*") },
            Span { italic: true, ..t(" b") },
        ]);
    }

    #[test]
    fn url_end_trailing_parens_is_linear() {
        // A URL at the 4096-byte text cap ending in a long run of `)`: every one is
        // unbalanced and stripped. Counting parentheses once keeps this linear; recounting
        // per stripped character cost tens of milliseconds, paid on every TUI redraw.
        let u = format!("https://x.y/({}", "a".repeat(2047));
        let text = format!("{u}{}", ")".repeat(4096 - u.len()));
        assert_eq!(text.len(), 4096);
        let c: Vec<char> = text.chars().collect();
        let started = std::time::Instant::now();
        let e = url_end(&c, 0);
        let took = started.elapsed();
        // The one `(` keeps one `)`.
        assert_eq!(c[..e].iter().collect::<String>(), format!("{u})"));
        assert!(took < std::time::Duration::from_millis(5), "url_end took {took:?}");
        assert_eq!(spans(&text), vec![Span { link: Some(format!("{u})")), ..t(&format!("{u})")) }, t(&")".repeat(4096 - u.len() - 1))]);
    }

    #[test]
    fn links() {
        let u = "https://example.org/x_(y)";
        assert_eq!(spans(&format!("see {u}.")), vec![
            t("see "),
            Span { link: Some(u.into()), ..t(u) },
            t("."),
        ]);
        assert_eq!(spans("[the docs](https://ex.org/d) ok"), vec![
            Span { link: Some("https://ex.org/d".into()), ..t("the docs") },
            t(" ok"),
        ]);
        // only http(s) targets; anything else is text
        assert_eq!(spans("[x](javascript:alert(1))"), vec![t("[x](javascript:alert(1))")]);
        assert_eq!(spans("xhttp://a.b"), vec![t("xhttp://a.b")]);
        // underscores in URLs aren't emphasis
        let u2 = "https://a.b/_x_";
        assert_eq!(spans(u2), vec![Span { link: Some(u2.into()), ..t(u2) }]);
    }

    #[test]
    fn blocks() {
        let b = parse("# Title\n> quoted *bit*\n- one\n  - two\n3. three\nplain #general\n#nothash");
        assert_eq!(b[0], Block::Heading { level: 1, spans: vec![t("Title")] });
        assert_eq!(b[1], Block::Quote { spans: vec![t("quoted "), Span { italic: true, ..t("bit") }] });
        assert_eq!(b[2], Block::Bullet { indent: 0, spans: vec![t("one")] });
        assert_eq!(b[3], Block::Bullet { indent: 1, spans: vec![t("two")] });
        assert_eq!(b[4], Block::Ordered { indent: 0, marker: "3.".into(), spans: vec![t("three")] });
        assert_eq!(b[5], Block::Para { spans: vec![t("plain #general")] });
        assert_eq!(b[6], Block::Para { spans: vec![t("#nothash")] });
        assert_eq!(parse(">_<")[0], Block::Para { spans: vec![t(">_<")] });
    }

    #[test]
    fn code_blocks() {
        assert_eq!(parse("```rust\nfn main() {}\n  x\n```\nafter"), vec![
            Block::Code { lang: Some("rust".into()), text: "fn main() {}\n  x".into() },
            Block::Para { spans: vec![t("after")] },
        ]);
        assert_eq!(parse("```ls -la```"), vec![Block::Code { lang: None, text: "ls -la".into() }]);
        // unclosed: literal
        assert_eq!(parse("```oops\nmore"), vec![
            Block::Para { spans: vec![t("```oops")] },
            Block::Para { spans: vec![t("more")] },
        ]);
        // markup inside code is not parsed
        assert_eq!(parse("```\n**x**\n```")[0], Block::Code { lang: None, text: "**x**".into() });
    }

    #[test]
    fn plain_strips_markup() {
        assert_eq!(plain("**hi** _there_ `x`"), "hi there x");
        assert_eq!(plain("- a\n> b"), "• a\n> b");
    }
}
