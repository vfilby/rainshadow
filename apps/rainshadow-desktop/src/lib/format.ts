// Pure display helpers shared by components and tests. No Svelte, no backend.

import type { ChatLineDto } from "./api";

/** Number of nick colour slots; same as the TUI's PALETTE (crates/rainshadow-tui/src/format.rs). */
export const NICK_COLORS = 12;

/**
 * Stable per-nick colour slot: FNV-1a over the lowercased UTF-8 nick, mod 12. Identical
 * to the TUI's `nick_color`, so a nick has the same slot in both clients.
 */
export function nickColorIndex(nick: string): number {
  let h = 0x811c9dc5;
  for (const b of new TextEncoder().encode(nick.toLowerCase())) {
    h ^= b;
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h % NICK_COLORS;
}

/** CSS custom property holding the nick's colour (defined per theme in app.css). */
export function nickColorVar(nick: string): string {
  return `var(--nick-${nickColorIndex(nick)})`;
}

/** `HH:MM` in local time. */
export function hhmm(tsMs: number): string {
  const d = new Date(tsMs);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/**
 * The time shown on a message: `HH:MM` for today (local), and the date too for earlier days,
 * e.g. "Dec 26, 14:02" (locale order), with the year only when it isn't this year. 24-hour,
 * like `hhmm`.
 */
export function lineTime(tsMs: number, now: number = Date.now()): string {
  if (dayKey(tsMs) === dayKey(now)) return hhmm(tsMs);
  const d = new Date(tsMs);
  const fmt = d.getFullYear() !== new Date(now).getFullYear() ? withYear() : thisYear();
  return fmt.format(d);
}

const DATE_TIME: Intl.DateTimeFormatOptions = { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23" };
let thisYearFmt: Intl.DateTimeFormat | null = null;
let withYearFmt: Intl.DateTimeFormat | null = null;
const thisYear = () => (thisYearFmt ??= new Intl.DateTimeFormat(undefined, DATE_TIME));
const withYear = () => (withYearFmt ??= new Intl.DateTimeFormat(undefined, { ...DATE_TIME, year: "numeric" }));

/** East Asian wide characters, about two monospace cells each. */
const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe4f\uff00-\uff60\uffe0-\uffe6]/u;

/**
 * Log layout's time column for lines stamped with `lineTime`: null while every stamp is a
 * plain `HH:MM` (the stylesheet's 3.4em fits it), else a CSS width that fits the longest one
 * (stamps are monospace at --text-xs, about 0.62 of the font size a cell).
 */
export function timeColumn(stamps: Iterable<string>): string | null {
  let cells = 0;
  for (const s of stamps) {
    if (s.length <= 5) continue;
    let n = 0;
    for (const ch of s) n += WIDE.test(ch) ? 2 : 1;
    cells = Math.max(cells, n);
  }
  return cells ? `max(3.4em, calc(${cells} * 0.62 * var(--text-xs, 11px)))` : null;
}

/** Local calendar day key, for day separators. */
export function dayKey(tsMs: number): string {
  const d = new Date(tsMs);
  return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;
}

/** "Today", "Yesterday", or e.g. "Tuesday, 8 December". */
export function dayLabel(tsMs: number, now: number = Date.now()): string {
  if (dayKey(tsMs) === dayKey(now)) return "Today";
  if (dayKey(tsMs) === dayKey(now - 86_400_000)) return "Yesterday";
  return new Date(tsMs).toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
}

function escapeRe(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Does `text` mention `nick`? Case-insensitive, on word boundaries (nick chars are
 * letters, digits and `-_[]\`^{}|~`), the same rule core's `mentions_me` uses (GUI.md §8 C3).
 */
export function mentions(text: string, nick: string): boolean {
  if (!nick) return false;
  const re = new RegExp(`(^|[^\\p{L}\\p{N}_\\-\\[\\]\\\\\`^{}|~])${escapeRe(nick)}($|[^\\p{L}\\p{N}_\\-\\[\\]\\\\\`^{}|~])`, "iu");
  return re.test(text);
}

/**
 * Whether to highlight a line: core's `mentions_me` (one definition shared with the TUI).
 * The local matcher is only a fallback for lines without it (client-side info lines).
 */
export function lineMentionsMe(line: ChatLineDto, myNick: string | null): boolean {
  if (line.mine || line.kind === "notice") return false;
  if (typeof line.mentions_me === "boolean") return line.mentions_me;
  return myNick ? mentions(line.text, myNick) : false;
}

/** One-line snippet for reply quotes. */
export function snippet(text: string, max = 80): string {
  const one = text.replace(/\s+/g, " ").trim();
  return one.length > max ? `${one.slice(0, max - 1)}…` : one;
}

/**
 * Fuzzy subsequence score for the quick switcher: null if `query` isn't a subsequence of
 * `target`; otherwise higher is better (prefix and consecutive matches score more).
 */
export function fuzzyScore(query: string, target: string): number | null {
  const q = query.toLowerCase().replace(/\s+/g, "");
  const t = target.toLowerCase();
  if (!q) return 0;
  let score = 0;
  let ti = 0;
  let run = 0;
  for (let qi = 0; qi < q.length; qi++) {
    const c = q[qi]!;
    let found = -1;
    for (let j = ti; j < t.length; j++) {
      if (t[j] === c) {
        found = j;
        break;
      }
    }
    if (found < 0) return null;
    run = found === ti ? run + 1 : 1;
    score += 1 + run * 2 + (found === 0 ? 5 : 0) + (found > 0 && /[\s#._-]/.test(t[found - 1]!) ? 3 : 0);
    ti = found + 1;
  }
  return score - t.length * 0.01;
}

/** Group 32 hex chars as `5ac6 f8a0 …` (the core's `grouped()` format). */
export function groupHex(hex: string): string {
  return hex.match(/.{1,4}/g)?.join(" ") ?? hex;
}

/** base64url (no padding) → lowercase hex. Returns null on bad input. */
export function b64urlToHex(s: string): string | null {
  try {
    const std = s.replace(/-/g, "+").replace(/_/g, "/");
    const bin = atob(std + "=".repeat((4 - (std.length % 4)) % 4));
    return [...bin].map((c) => c.charCodeAt(0).toString(16).padStart(2, "0")).join("");
  } catch {
    return null;
  }
}

/**
 * Strip whitespace and box-drawing characters from a pasted invite or creation link (same rules as
 * `rainshadow_commands::clean_link`; the bridge cleans again in Rust). A gap with a line break or
 * a box-drawing character is a wrapped line; a gap of plain spaces ends the link, so
 * `<link> Day2 vince` doesn't glue the words onto the link.
 */
export function cleanLink(s: string): string {
  const i = s.indexOf("rainshadow://");
  const rest = i >= 0 ? s.slice(i) : s;
  let link = "";
  for (const m of rest.matchAll(/([^\s─-╿]+)|([\s─-╿]+)/g)) {
    if (m[1]) link += m[1];
    else if (!/[\r\n─-╿]/.test(m[2]!) && m.index! + m[0].length < rest.length) break;
  }
  return link;
}

/** The inviter fingerprint carried in an invite link, grouped hex, or null. */
export function inviteFingerprint(link: string): string | null {
  const m = /[?&]fp=([A-Za-z0-9_-]+)/.exec(cleanLink(link));
  if (!m) return null;
  const hex = b64urlToHex(m[1]!);
  return hex ? groupHex(hex) : null;
}

/** The server host[:port] an invite or creation link points at, or null. */
export function inviteServer(link: string): string | null {
  const m = /^rainshadow:\/\/([^/?#]+)/.exec(cleanLink(link));
  return m ? m[1]! : null;
}

/** Does pasted/typed text contain a `rainshadow://` link (invite or creation)? */
export function hasInviteLink(text: string): boolean {
  return text.includes("rainshadow://");
}

/** Is this a network creation link (`rainshadow://host/create?v=3&tls=0&t=<ticket>`, SPEC §7.1)? */
export function isCreationLink(link: string): boolean {
  return /^rainshadow:\/\/[^/?#]+\/create\?/.test(cleanLink(link));
}

/** The ticket of a creation link, or null when it's not one or has none. */
export function creationTicket(link: string): string | null {
  if (!isCreationLink(link)) return null;
  return /[?&]t=([A-Za-z0-9_-]+)/.exec(cleanLink(link))?.[1] ?? null;
}

/** Normalize a channel name: trim, lowercase, leading `#`. */
export function chanName(s: string): string {
  const t = s.trim().toLowerCase();
  return t.startsWith("#") ? t : `#${t}`;
}

/** Split text into plain and `http(s)` link parts (links render as non-fetching text). */
export function linkParts(text: string): Array<{ text: string; url: boolean }> {
  const out: Array<{ text: string; url: boolean }> = [];
  const re = /https?:\/\/[^\s<>"]+/g;
  let last = 0;
  for (const m of text.matchAll(re)) {
    if (m.index! > last) out.push({ text: text.slice(last, m.index), url: false });
    out.push({ text: m[0], url: true });
    last = m.index! + m[0].length;
  }
  if (last < text.length) out.push({ text: text.slice(last), url: false });
  return out;
}
