// Conversation layout (REDESIGN §3): pure helpers shared by MessageList, MessageLine,
// ThreadPanel and the composer, and their unit tests. No Svelte, no backend.
//
// * rows: day headings, the unread line, runs (Letter), weather lines and seams
// * sentences: unread line, thread hints, reactions, file expiry, audience line
// * select mode: which single-letter key does what

import type { ChatLineDto, Density } from "./api";
import { dayKey, hhmm, mentions } from "./format";
import { here } from "./platform";

/** A line as the list holds it (UiLine without importing the state module). */
export type RowLine = ChatLineDto & { _k: string; local?: boolean };

export type { Density };

/** Runs break after this gap (calm P1: same sender, under 5 minutes). */
export const RUN_GAP_MS = 5 * 60_000;

/** One membership change in a channel (trust P2; core C16 or derived from a notice). */
export interface Seam {
  /** `added` (someone added them), `joined` (they joined an open channel), `left`,
   *  `removed`, `removing` (removal in progress), `you_joined` (late joiner's origin),
   *  `from_device` (my other device brought this one in; origin), `created` (origin card). */
  action: "added" | "joined" | "leaving" | "left" | "removed" | "removing" | "you_joined" | "from_device" | "created";
  nick: string;
  actor: string | null;
  reason: string | null;
  /** How many can read from here on, when known exactly. */
  can_read: number | null;
  /** Messages before this line, when known exactly (else "earlier messages"). */
  earlier: number | null;
}

export type Row<L extends RowLine = RowLine> =
  | { type: "day"; key: string; ts: number }
  | { type: "unread"; key: string }
  | { type: "weather"; key: string; lines: L[] }
  | { type: "seam"; key: string; line: L; seam: Seam }
  | { type: "line"; key: string; line: L; head: boolean };

/** Who a run belongs to: the member id, or the nick for lines without one. */
function sender(l: RowLine): string {
  return l.from ?? `nick:${l.nick}`;
}

/** How a webhook's lines name their sender (core `HOOK_NICK_PREFIX`); no nick starts like this. */
export const HOOK_NICK_PREFIX = "~";

/** A webhook entry (SPEC §8.12). Each one is its own event, so it never joins a run: it
 *  keeps its name and time, and the line after it starts fresh too. */
export function isHookLine(l: Pick<RowLine, "kind" | "nick">): boolean {
  return l.kind === "privmsg" && l.nick.startsWith(HOOK_NICK_PREFIX);
}

/** A line's seam: core's member change (C16, `change`), else derived from a channel's
 *  membership notice (lines from before C16 was recorded). */
export function seamOf(l: RowLine, channel: boolean, myNick: string | null): Seam | null {
  const c = l.change;
  if (c) {
    const base = { nick: c.nick, actor: c.actor_nick, reason: c.reason, can_read: c.can_read, earlier: null };
    switch (c.kind) {
      case "created":
        return { ...base, action: "created", nick: c.me ? "you" : c.nick };
      case "joined":
      case "added":
        if (c.me && c.kind === "added" && c.actor !== null && c.actor === c.member) return { ...base, action: "from_device" };
        return { ...base, action: c.me ? "you_joined" : c.kind };
      case "leaving":
        return { ...base, action: c.in_progress ? "leaving" : "left" };
      case "removing":
        return { ...base, action: c.in_progress ? "removing" : "removed" };
      case "left":
      case "removed":
        return { ...base, action: c.kind };
    }
  }
  if (!channel || l.kind !== "notice" || l.local) return null;
  return derivedSeam(l, myNick);
}

/**
 * A seam from today's membership notices in a channel (`-->` / `<--`), until core sends
 * C16 seams. Counts are unknown here, so the copy says "earlier messages".
 */
export function derivedSeam(l: RowLine, myNick: string | null): Seam | null {
  const t = l.text;
  let m: RegExpExecArray | null;
  const base = { actor: null, reason: null, can_read: null, earlier: null };
  if (l.nick === "-->") {
    if (/^you have created /.test(t)) return { ...base, action: "created", nick: "you" };
    if ((m = /^(\S+) (?:has )?joined \S+/.exec(t))) {
      const nick = m[1]!;
      return { ...base, action: myNick && nick === myNick ? "you_joined" : "joined", nick };
    }
    if ((m = /^(\S+) (?:was )?added (\S+)/.exec(t))) return { ...base, action: "added", actor: m[1]!, nick: m[2]! };
    return null;
  }
  if (l.nick === "<--") {
    if ((m = /^(\S+) was removed from \S+ by (\S+)(?: \((.*)\))?/.exec(t)))
      return { ...base, action: "removed", nick: m[1]!, actor: m[2]!, reason: m[3] ?? null };
    if ((m = /^(\S+) (?:has )?left \S+(?: \((.*)\))?/.exec(t)))
      return { ...base, action: "left", nick: m[1]!, reason: m[2] ?? null };
  }
  return null;
}

/** Notices that fold into a weather line: everything but client info lines (command output). */
function isWeather(l: RowLine): boolean {
  return l.kind === "notice" && !l.local;
}

/**
 * The list's rows. Letter: runs (one name per run), adjacent notices folded into one weather
 * line. Log: one row per line, nothing folded. Seams stand alone in both and break runs; so do
 * day changes, the unread line and `/me` lines.
 */
export function buildRows<L extends RowLine>(
  lines: L[],
  opts: { density: Density; dividerKey?: string | null; channel?: boolean; myNick?: string | null },
): Row<L>[] {
  const out: Row<L>[] = [];
  let prev: L | null = null;
  let weather: { type: "weather"; key: string; lines: L[] } | null = null;
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i]!;
    let broke = false;
    if (!prev || dayKey(prev.ts_ms) !== dayKey(l.ts_ms)) {
      out.push({ type: "day", key: `day:${l._k}`, ts: l.ts_ms });
      broke = true;
      weather = null;
    }
    if (opts.dividerKey && opts.dividerKey === l._k) {
      out.push({ type: "unread", key: "unread" });
      broke = true;
      weather = null;
    }
    const seam = seamOf(l, !!opts.channel, opts.myNick ?? null);
    if (seam) {
      out.push({ type: "seam", key: l._k, line: l, seam });
      weather = null;
      prev = l;
      continue;
    }
    if (opts.density === "letter" && isWeather(l)) {
      if (weather) weather.lines.push(l);
      else {
        weather = { type: "weather", key: `w:${l._k}`, lines: [l] };
        out.push(weather);
      }
      prev = l;
      continue;
    }
    weather = null;
    const head =
      opts.density === "log" ||
      broke ||
      !prev ||
      prev.kind !== l.kind ||
      l.kind !== "privmsg" ||
      sender(prev) !== sender(l) ||
      isHookLine(l) ||
      isHookLine(prev) ||
      l.ts_ms - prev.ts_ms >= RUN_GAP_MS ||
      out[out.length - 1]!.type !== "line";
    out.push({ type: "line", key: l._k, line: l, head });
    prev = l;
  }
  return out;
}

// ----- sentences -----

/** "3 new since you stepped away at 18:20", or "3 new" without the time (C14). */
export function unreadLabel(count: number, sinceMs: number | null | undefined): string {
  const n = count > 0 ? `${count} new` : "new";
  return sinceMs ? `${n} since you stepped away at ${hhmm(sinceMs)}` : n;
}

/** Short phrase for one weather notice: "granny joined", "blackberry set the topic to “…”". */
export function weatherPhrase(l: RowLine): string {
  const t = l.text;
  let m: RegExpExecArray | null;
  if ((m = /^(\S+) has changed the topic to: (.*)$/.exec(t))) return `${m[1]} set the topic to “${m[2]}”`;
  if ((m = /^topic: (.*) \(set by (\S+)\)$/.exec(t))) return `${m[2]} set the topic to “${m[1]}”`;
  if ((m = /^(\S+) (?:has )?joined \S+$/.exec(t))) return `${m[1]} joined`;
  if ((m = /^(\S+) (?:has )?left \S+(?: \(.*\))?$/.exec(t))) return `${m[1]} left`;
  return t;
}

/** The folded line: phrases joined with " · " (the time goes after it, separately). */
export function weatherSentence(ls: RowLine[]): string {
  return ls.map(weatherPhrase).join(" · ");
}

/** The words of a seam: headline and the consequence line (trust P2). */
export function seamText(s: Seam, where: string): { mark: string; head: string; after: string } {
  const read = s.can_read !== null ? `${s.can_read} can read from here on.` : "";
  const earlier = s.earlier !== null ? `The ${s.earlier} messages above` : "Earlier messages";
  switch (s.action) {
    case "created":
      return {
        mark: "",
        head: `${s.nick === "you" ? "You" : s.nick} made ${where} here.`,
        after: "Only the people added from now on can read it, from the moment they arrive.",
      };
    case "you_joined":
      return {
        mark: "",
        head: `You joined ${where} here.`,
        after: "What was said before stays with the people who were here for it.",
      };
    case "from_device":
      return {
        mark: "",
        head: `${where} came to this device from your other one.`,
        after: "You're in it there; anything said before this arrives from that device.",
      };
    case "added":
    case "joined":
      return {
        mark: `+ ${s.nick}`,
        head: [s.action === "added" && s.actor ? `${s.actor} added ${s.nick}.` : `${s.nick} joined.`, read].filter(Boolean).join(" "),
        after: `${s.nick} sees what's said after this line. ${earlier} stay with the people who were here for them.`,
      };
    case "removing":
    case "leaving":
      return {
        mark: `− ${s.nick}`,
        head: s.action === "leaving" ? `${s.nick} is leaving…` : `removing ${s.nick}…`,
        after: `Until this lands (usually seconds), ${s.nick} may still receive new messages.`,
      };
    case "left":
    case "removed": {
      const why = s.reason ? ` (“${s.reason}”)` : "";
      const head = s.action === "removed" && s.actor ? `${s.actor} removed ${s.nick}${why}.` : `${s.nick} left ${where}${why}.`;
      return {
        mark: `− ${s.nick}`,
        head: [head, read].filter(Boolean).join(" "),
        after: `Nothing after this line reaches ${s.nick}. What ${s.nick} saw before stays on ${s.nick}'s device; rainshadow can't take it back.`,
      };
    }
  }
}

/** Names for a list: "a", "a and b", "a, b and c". */
export function andList(xs: string[]): string {
  if (xs.length <= 1) return xs.join("");
  return `${xs.slice(0, -1).join(", ")} and ${xs[xs.length - 1]}`;
}

/** "3 replies · ruffles, granny · last 18:51 · 1 new · following" (calm P6, nav P4). */
export function threadHint(o: {
  count: number;
  nicks: string[];
  lastMs?: number | null;
  /** New replies: a count, or `true` when only "some" is known. */
  fresh?: number | boolean;
  following?: boolean;
}): string {
  const parts = [`${o.count} ${o.count === 1 ? "reply" : "replies"}`];
  const who = [...new Set(o.nicks)];
  if (who.length > 0) parts.push(who.length > 3 ? `${who.slice(0, 3).join(", ")} +${who.length - 3}` : who.join(", "));
  if (o.lastMs) parts.push(`last ${hhmm(o.lastMs)}`);
  if (o.fresh) parts.push(o.fresh === true ? "new" : `${o.fresh} new`);
  if (o.following) parts.push("following");
  return parts.join(" · ");
}

/** Reaction chip: names up to three people (you as "you"), then a count; the label lists everyone. */
export function reactionText(emoji: string, nicks: string[], me: string | null): { shown: string; label: string } {
  const names = nicks.map((n) => (n === me ? "you" : n));
  // "you" last reads better: "blackberry, granny and you"
  const ordered = [...names.filter((n) => n !== "you"), ...names.filter((n) => n === "you")];
  const shown = ordered.length <= 3 ? ordered.join(", ") : String(ordered.length);
  return { shown, label: `${emoji} from ${andList(ordered)}` };
}

/** Split text around whole-word mentions of `nick` (same boundary rule as `mentions`). */
export function splitMention(text: string, nick: string | null): Array<{ text: string; hit: boolean }> {
  if (!nick || !mentions(text, nick)) return [{ text, hit: false }];
  const word = "[\\p{L}\\p{N}_\\-\\[\\]\\\\`^{}|~]";
  const re = new RegExp(`(?<!${word})${nick.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?!${word})`, "giu");
  const out: Array<{ text: string; hit: boolean }> = [];
  let last = 0;
  for (const m of text.matchAll(re)) {
    if (m.index! > last) out.push({ text: text.slice(last, m.index), hit: false });
    out.push({ text: m[0], hit: true });
    last = m.index! + m[0].length;
  }
  if (last < text.length) out.push({ text: text.slice(last), hit: false });
  return out;
}

/** "23 Dec" */
export function shortDate(ms: number): string {
  return new Date(ms).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

/** File card expiry (trust P10): before and after the server drops the chunks. */
export function fileExpiry(sentMs: number, ttlSecs: number | null | undefined, cached: boolean, now: number = Date.now()): string | null {
  if (!ttlSecs) return null;
  const until = sentMs + ttlSecs * 1000;
  const kept = cached ? ` Kept on ${here()}.` : "";
  if (now < until) return `On the server until ${shortDate(until)}, then only in copies people opened.${kept}`;
  return cached ? `Gone from the server on ${shortDate(until)}. Kept on ${here()}.` : `Gone from the server on ${shortDate(until)}.`;
}

/** The audience line above the composer (trust P1). */
export function audience(o: {
  kind: "channel" | "query" | "network" | "status";
  others: string[];
  closed?: boolean;
  inviteOnly?: boolean;
  title: string;
  network: string;
}): { lead: string; names: string[]; more: number; fact: string } | null {
  if (o.kind === "status" || o.kind === "network") return null;
  const others = [...o.others].sort((a, b) => a.localeCompare(b));
  if (o.kind === "query") {
    const who = others[0] ?? o.title;
    return { lead: "Sealed for", names: [who], more: 0, fact: `only ${who}` };
  }
  const fact = o.closed
    ? `nobody else on ${o.network} knows ${o.title.replace(/~.*$/, "")} exists`
    : o.inviteOnly
      ? `members add people; anyone on ${o.network} can see it exists`
      : `anyone on ${o.network} can join and read from then on`;
  if (others.length > 6) return { lead: "Sealed for", names: [], more: others.length + 1, fact };
  return { lead: "Sealed for", names: others, more: 0, fact };
}

// ----- select mode (keys P3) -----

export type SelectAction =
  | "up"
  | "down"
  | "first"
  | "last"
  | "reply"
  | "thread"
  | "react"
  | "edit"
  | "copy"
  | "unread"
  | "why"
  | "save"
  | "open"
  | "exit";

/**
 * What a key does while a line is selected. Letters match on `code` (so ⌥ layouts and
 * non-US keyboards work); `+` on the key it produces. Null: not ours, let it through.
 */
export function selectAction(
  e: { key: string; code?: string; altKey?: boolean; metaKey?: boolean; ctrlKey?: boolean; shiftKey?: boolean },
  line: { mine: boolean; id: string | null; hasThread: boolean; hasFile?: boolean; hasLink?: boolean },
): SelectAction | null {
  if (e.metaKey || e.ctrlKey) return null;
  if (e.key === "ArrowUp") return "up";
  if (e.key === "ArrowDown") return "down";
  if (e.key === "Home") return "first";
  if (e.key === "End") return "last";
  if (e.key === "Escape") return "exit";
  if (e.altKey) return null;
  if (e.key === "+" || (e.code === "Equal" && e.shiftKey)) return line.id ? "react" : null;
  const letter = e.code?.startsWith("Key") ? e.code.slice(3).toLowerCase() : e.key.toLowerCase();
  if (e.shiftKey) return null;
  if (!line.id) return null;
  switch (letter) {
    case "r":
      return "reply";
    case "t":
      return "thread";
    case "e":
      return line.mine ? "edit" : null;
    case "y":
      return "copy";
    case "u":
      return line.mine ? null : "unread";
    case "i":
      return line.id ? "why" : null;
    case "s":
      return line.hasFile ? "save" : null;
    case "o":
      return line.hasFile || line.hasLink ? "open" : null;
  }
  return null;
}

/** A select-mode key aimed at one line (MessageList → MessageLine); `n` makes repeats distinct. */
export type LineCommand = { action: "react" | "edit" | "why" | "copy" | "unread"; n: number };

/** The composer's mode line while selecting: which keys apply to this line (s and o only
 *  on a line with a file; o alone on a line with a link). */
export function selectKeys(line: {
  mine: boolean;
  id: string | null;
  file?: unknown;
  link?: boolean;
}): Array<{ key: string; word: string; on: boolean }> {
  const id = !!line.id;
  const file = id && !!line.file;
  const link = id && !file && !!line.link;
  return [
    { key: "r", word: "reply", on: id },
    { key: "t", word: "thread", on: id },
    { key: "+", word: "react", on: id },
    { key: "e", word: "edit", on: id && line.mine },
    { key: "y", word: "copy id", on: id },
    { key: "u", word: "unread", on: id && !line.mine },
    { key: "i", word: "info", on: id },
    ...(file
      ? [
          { key: "s", word: "save", on: true },
          { key: "o", word: "open", on: true },
        ]
      : link
        ? [{ key: "o", word: "open link", on: true }]
        : []),
  ];
}
