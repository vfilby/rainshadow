// Chat markdown: a port of `rainshadow_commands::markdown` (the TUI's), so a message looks
// the same in both clients. markdown.test.ts checks it against cases generated from Rust
// (UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture). Change both together.
//
// Line-oriented like chat: every line is its own block. Blocks: paragraphs, `#`–`###`
// headings, `> ` quotes, `- `/`* `/`+ ` and `1.`/`1)` list items, fenced ``` code (unclosed
// stays literal). Inline: **bold**, *italic*/_italic_, ***both***, ~~strike~~, `code`,
// [text](https://…) and bare http(s) links, `\` escapes. Links are data here: never fetched;
// the desktop opens one in the browser when the reader clicks it (Markdown.svelte, `open_link`).

export interface MdSpan {
  text: string;
  bold?: true;
  italic?: true;
  strike?: true;
  code?: true;
  /** Link target (http/https only). */
  link?: string;
}

export type MdBlock =
  | { kind: "para"; spans: MdSpan[] }
  | { kind: "heading"; level: number; spans: MdSpan[] }
  | { kind: "quote"; spans: MdSpan[] }
  | { kind: "bullet"; indent: number; spans: MdSpan[] }
  | { kind: "ordered"; indent: number; marker: string; spans: MdSpan[] }
  | { kind: "code"; lang?: string; text: string };

interface Style {
  bold: boolean;
  italic: boolean;
  strike: boolean;
}

const ALNUM = /[\p{Alphabetic}\p{N}]/u;
const SPACE = /\s/u;
const PUNCT = /[!-/:-@[-`{-~]/;
const LANG = /^[\p{Alphabetic}\p{N}+\-#._]+$/u;
const isAlnum = (c: string | undefined) => c !== undefined && ALNUM.test(c);
const isSpace = (c: string | undefined) => c !== undefined && SPACE.test(c);
const bytes = (s: string) => new TextEncoder().encode(s).length;
const trimLead = (s: string) => s.replace(/^[ \t]+/, "");

export function parseMarkdown(text: string): MdBlock[] {
  const lines = text.split("\n").map((l) => (l.endsWith("\r") ? l.slice(0, -1) : l));
  const out: MdBlock[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i]!;
    const t = trimLead(line);
    if (t.startsWith("```")) {
      const rest = t.slice(3);
      if (rest.length > 3 && rest.endsWith("```")) {
        out.push({ kind: "code", text: rest.slice(0, -3) });
        i++;
        continue;
      }
      let end = -1;
      for (let j = i + 1; j < lines.length; j++) {
        if (trimLead(lines[j]!).startsWith("```")) {
          end = j;
          break;
        }
      }
      if (end >= 0) {
        const info = rest.trim();
        const isLang = info !== "" && LANG.test(info);
        const body: string[] = [];
        if (info !== "" && !isLang) body.push(rest);
        body.push(...lines.slice(i + 1, end));
        const b: MdBlock = { kind: "code", text: body.join("\n") };
        if (isLang) b.lang = info;
        out.push(b);
        i = end + 1;
        continue;
      }
    }
    out.push(blockLine(line, t));
    i++;
  }
  return out;
}

function blockLine(line: string, t: string): MdBlock {
  let lead = 0;
  for (const c of line.slice(0, line.length - t.length)) lead += c === "\t" ? 4 : 1;
  const indent = Math.min(Math.floor(lead / 2), 4);
  let hashes = 0;
  while (t[hashes] === "#") hashes++;
  if (hashes >= 1 && hashes <= 3 && t[hashes] === " ") {
    const rest = t.slice(hashes + 1);
    if (rest.trim() !== "") return { kind: "heading", level: hashes, spans: inline(rest.trim()) };
  }
  if (t === ">") return { kind: "quote", spans: [] };
  if (t.startsWith("> ")) return { kind: "quote", spans: inline(t.slice(2)) };
  for (const m of ["- ", "* ", "+ "]) {
    if (t.startsWith(m)) {
      const rest = t.slice(2);
      if (rest.trim() !== "") return { kind: "bullet", indent, spans: inline(rest.trimStart()) };
    }
  }
  let digits = 0;
  while (digits < t.length && t[digits]! >= "0" && t[digits]! <= "9") digits++;
  if (digits >= 1 && digits <= 3) {
    const after = t.slice(digits);
    for (const d of [".", ")"]) {
      if (after.startsWith(`${d} `)) {
        const rest = after.slice(2);
        if (rest.trim() !== "") {
          return { kind: "ordered", indent, marker: t.slice(0, digits + 1), spans: inline(rest.trimStart()) };
        }
      }
    }
  }
  return { kind: "para", spans: inline(line) };
}

/** Parse inline markup. */
export function inline(text: string): MdSpan[] {
  const out: MdSpan[] = [];
  inlineInto(Array.from(text), { bold: false, italic: false, strike: false }, null, out);
  return out;
}

function same(a: MdSpan, b: MdSpan): boolean {
  return !!a.bold === !!b.bold && !!a.italic === !!b.italic && !!a.strike === !!b.strike && !!a.code === !!b.code && a.link === b.link;
}

function push(out: MdSpan[], span: MdSpan): void {
  if (span.text === "") return;
  const last = out[out.length - 1];
  if (last && same(last, span)) {
    last.text += span.text;
    return;
  }
  out.push(span);
}

function styled(text: string, st: Style, link: string | null, code = false): MdSpan {
  const s: MdSpan = { text };
  if (st.bold) s.bold = true;
  if (st.italic) s.italic = true;
  if (st.strike) s.strike = true;
  if (code) s.code = true;
  if (link !== null) s.link = link;
  return s;
}

function runLen(c: string[], i: number, ch: string): number {
  let n = 0;
  while (i + n < c.length && c[i + n] === ch) n++;
  return n;
}

/** [index of the closing backtick run, run length] for the code span opened at `i`. */
function codeEnd(c: string[], i: number): [number, number] | null {
  const r = runLen(c, i, "`");
  let j = i + r;
  while (j < c.length) {
    if (c[j] === "`") {
      const r2 = runLen(c, j, "`");
      if (r2 === r) return [j, r];
      j += r2;
    } else {
      j++;
    }
  }
  return null;
}

function isUrlStart(c: string[], i: number): boolean {
  const rest = c.slice(i, Math.min(c.length, i + 8)).join("");
  return (rest.startsWith("http://") || rest.startsWith("https://")) && (i === 0 || !isAlnum(c[i - 1]));
}

function urlEnd(c: string[], i: number): number {
  let j = i;
  while (j < c.length && !isSpace(c[j]) && !'<>"`'.includes(c[j]!)) j++;
  // Parentheses are counted once: stripping only ever removes a trailing `)`, so the
  // counts stay exact without rescanning (linear in the URL's length, no allocations).
  let opens = 0;
  let closes = 0;
  for (let k = i; k < j; k++) {
    if (c[k] === "(") opens++;
    else if (c[k] === ")") closes++;
  }
  while (j > i) {
    const last = c[j - 1]!;
    if (".,;:!?'*~".includes(last)) j--;
    else if (last === ")" && closes > opens) {
      j--;
      closes--;
    } else break;
  }
  return j;
}

function findClose(c: string[], from: number, ch: string, len: number): number | null {
  let j = from;
  while (j < c.length) {
    const x = c[j];
    if (x === "\\") {
      j += 2;
    } else if (x === "`") {
      const e = codeEnd(c, j);
      j = e ? e[0] + e[1] : j + runLen(c, j, "`");
    } else if (x === ch) {
      const r = runLen(c, j, ch);
      if (r === len && j > from && !isSpace(c[j - 1]) && (ch !== "_" || j + r >= c.length || !isAlnum(c[j + r]))) {
        return j;
      }
      j += r;
    } else {
      j++;
    }
  }
  return null;
}

/** `[label](http…)` at `i`: [end of label, url, end of the whole link]. */
function mdLink(c: string[], i: number): [number, string, number] | null {
  let close = -1;
  for (let k = i + 1; k < c.length; k++) {
    if (c[k] === "]") {
      close = k;
      break;
    }
  }
  if (close < 0 || close === i + 1 || c[close + 1] !== "(") return null;
  const start = close + 2;
  let end = -1;
  for (let k = start; k < c.length; k++) {
    if (c[k] === ")" || isSpace(c[k])) {
      end = k;
      break;
    }
  }
  if (end < 0 || c[end] !== ")" || !isUrlStart(c, start)) return null;
  return [close, c.slice(start, end).join(""), end + 1];
}

function inlineInto(c: string[], st: Style, link: string | null, out: MdSpan[]): void {
  let buf = "";
  const flush = () => {
    if (buf !== "") {
      push(out, styled(buf, st, link));
      buf = "";
    }
  };
  let i = 0;
  while (i < c.length) {
    const ch = c[i]!;
    if (ch === "\\" && i + 1 < c.length && PUNCT.test(c[i + 1]!)) {
      buf += c[i + 1];
      i += 2;
      continue;
    }
    if (ch === "`") {
      const r = runLen(c, i, "`");
      const e = codeEnd(c, i);
      if (e && e[0] > i + r) {
        flush();
        let code = c.slice(i + r, e[0]).join("");
        if (bytes(code) > 2 && code.startsWith(" ") && code.endsWith(" ") && code.trim() !== "") code = code.slice(1, -1);
        push(out, styled(code, st, link, true));
        i = e[0] + r;
      } else {
        buf += c.slice(i, i + r).join("");
        i += r;
      }
      continue;
    }
    if (link === null && ch === "[") {
      const m = mdLink(c, i);
      if (m) {
        flush();
        inlineInto(c.slice(i + 1, m[0]), st, m[1], out);
        i = m[2];
        continue;
      }
    }
    if (link === null && ch === "h" && isUrlStart(c, i)) {
      const e = urlEnd(c, i);
      const url = c.slice(i, e).join("");
      if (bytes(url) > "https://".length) {
        flush();
        push(out, styled(url, st, url));
        i = e;
        continue;
      }
    }
    if (ch === "*" || ch === "_" || ch === "~") {
      const r = runLen(c, i, ch);
      const okLen = ch === "~" ? r === 2 : r <= 3;
      const opens = okLen && i + r < c.length && !isSpace(c[i + r]) && (ch !== "_" || i === 0 || !isAlnum(c[i - 1]));
      const j = opens ? findClose(c, i + r, ch, r) : null;
      if (j !== null) {
        flush();
        const inner = { ...st };
        if (ch === "~") inner.strike = true;
        else if (r === 1) inner.italic = true;
        else if (r === 2) inner.bold = true;
        else {
          inner.bold = true;
          inner.italic = true;
        }
        inlineInto(c.slice(i + r, j), inner, link, out);
        i = j + r;
        continue;
      }
      buf += c.slice(i, i + r).join("");
      i += r;
      continue;
    }
    buf += ch;
    i++;
  }
  flush();
}

/** The first link in a message (`o` on a selected line opens it), or null. */
export function firstLink(text: string): string | null {
  for (const b of parseMarkdown(text)) {
    if (b.kind === "code") continue;
    const s = b.spans.find((x) => x.link);
    if (s?.link) return s.link;
  }
  return null;
}

/** Text with the markup removed (reply quotes, snippets). */
export function mdPlain(text: string): string {
  return parseMarkdown(text)
    .map((b) => {
      if (b.kind === "code") return b.text;
      const s = b.spans.map((x) => x.text).join("");
      if (b.kind === "quote") return `> ${s}`;
      if (b.kind === "bullet") return `• ${s}`;
      if (b.kind === "ordered") return `${b.marker} ${s}`;
      return s;
    })
    .join("\n");
}
