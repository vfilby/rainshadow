// The ⌘K command palette's listing and ranking: a port of the TUI's palette
// (crates/rainshadow-tui/src/palette.rs) on the shared catalog and fuzzy score
// (rainshadow_commands::palette). Pure: the component feeds it state and acts on the choice.
// Phase R (keys P5, nav P9): icons instead of glyphs, key hints on rows, recents, a digit
// jumps to that buffer, and "Search messages for …" (local history only).

import { bufferKey, type BufferDto } from "./api";
import { fuzzyScore } from "./format";
import { here } from "./platform";
import catalog from "./palette.catalog.json";

/** Most items listed at once. */
export const LIMIT = 50;
/** Score taken off commands in an unscoped query (same as the TUI). */
const COMMAND_PENALTY = 1;

export type Args = "none" | "optional" | "required";
export interface CmdInfo {
  name: string;
  usage: string;
  what: string;
  args: Args;
}
/** Slash commands both clients support (generated from rainshadow-commands). */
export const CATALOG = catalog as CmdInfo[];

/** Shortcuts shown on rows (keys P5): people learn them where they look for the action. Mac
 *  glyphs; QuickSwitcher renders them through `platform.keys` (Ctrl+… on Windows and Linux). */
export const COMMAND_KEYS: Record<string, string> = {
  "network invite": "⌘I",
  search: "⌘F",
  names: "⌘⇧L",
  ids: "⌘⇧M",
  catchup: "⌘0",
  next: "⌥A",
  back: "⌥⇥",
  help: "⌘/",
};
export const ACTION_KEYS: Record<string, string> = {
  invite: "⌘I",
  new_channel: "⌘T",
  search: "⌘⇧F",
  settings: "⌘,",
  create_network: "⌘N",
  join_network: "⌘J",
  help: "⌘/",
};

export type Scope = "all" | "commands" | "channels" | "people";

/** `/…` commands, `#…` channels (the `#` stays in the text), `@…` people and DMs. */
export function scopeOf(query: string): [Scope, string] {
  const q = query.trimStart();
  if (q.startsWith("/")) return ["commands", q.slice(1)];
  if (q.startsWith("@")) return ["people", q.slice(1)];
  if (q.startsWith("#")) return ["channels", q];
  return ["all", q];
}

export type Target =
  | { kind: "buffer"; key: string }
  | { kind: "person"; network: string; nick: string }
  | { kind: "join"; network: string; name: string }
  | { kind: "command"; line: string; run: boolean }
  | { kind: "action"; id: string }
  | { kind: "search"; query: string };

/** Which list a row belongs to (section headers in the palette). */
export type Section = "jump" | "buffers" | "directory" | "people" | "recent" | "app" | "commands" | "search";

export interface Item {
  /** Unique, for keyed lists. */
  key: string;
  /** Text glyph (kept for the TUI-shaped tests); the GUI draws `icon`. */
  glyph: string;
  /** Icon name from the sprite, or "" for the `#`/`/` typography. */
  icon: string;
  label: string;
  hint: string;
  unread: number;
  mentions: number;
  target: Target;
  section: Section;
  /** Shortcut for this row (`⌘3`, `⌘I`). */
  kbd?: string;
  /** The buffer's number (⌘1–9, `12↩`). */
  num?: number;
  /** Network the row belongs to, for its colour. */
  network?: string;
  /** For commands: the catalog entry. */
  cmd?: CmdInfo;
}

export interface Sources {
  /** Buffers in sidebar order, status included; `num` = the sidebar number. */
  buffers: Array<{ dto: BufferDto; mentions: number; netName: string; num?: number }>;
  /** Members of every network, without me. */
  people: Array<{ network: string; netName: string; nick: string }>;
  /** Open channels from the directories; `joined` ones are already among the buffers. */
  listed: Array<{ network: string; netName: string; name: string; topic: string; joined: boolean }>;
  /** App actions that aren't slash commands (dialogs). */
  actions: Array<{ id: string; label: string; hint: string }>;
  /** Command lines run from here recently, newest first. */
  recents?: Array<{ line: string; at: number }>;
}

/** What a channel is matched on: without its `#` unless the query has one. */
function chanKey(name: string, text: string): string {
  return text.startsWith("#") ? name : name.replace(/^#+/, "");
}

function kbdFor(num: number | undefined): string | undefined {
  return num !== undefined && num >= 1 && num <= 9 ? `⌘${num}` : undefined;
}

export function paletteItems(src: Sources, query: string): Item[] {
  const [scope, raw] = scopeOf(query);
  const text = raw.trim();
  // `#` alone hasn't narrowed anything beyond the scope yet.
  const empty = text.replace(/^#+/, "") === "";
  const cands: Array<[Item, string]> = [];
  const lead: Item[] = [];

  // Digits jump to that buffer (keys P1: past 9, type `12↩`).
  if (scope === "all" && /^\d{1,3}$/.test(text)) {
    const b = src.buffers.find((x) => x.num === Number(text));
    if (b) {
      lead.push({
        key: `n:${text}`,
        glyph: "→",
        icon: "forward",
        label: b.dto.title,
        hint: `buffer ${text}${b.netName ? ` · ${b.netName}` : ""}`,
        unread: b.dto.unread,
        mentions: b.mentions,
        target: { kind: "buffer", key: bufferKey(b.dto.id) },
        section: "jump",
        kbd: kbdFor(b.num),
        num: b.num,
        network: b.dto.id.kind === "status" ? undefined : b.dto.id.network,
      });
    }
  }

  for (const b of src.buffers) {
    const id = b.dto.id;
    const keep = scope === "all" || (id.kind === "channel" && scope === "channels") || (id.kind === "query" && scope === "people");
    if (!keep) continue;
    const [glyph, icon, hint] =
      id.kind === "status"
        ? ["◆", "info", "global notices"]
        : id.kind === "network"
          ? ["◆", "ridge", "network"]
          : id.kind === "channel"
            ? ["#", b.dto.closed ? "lock" : "", b.dto.closed ? `secret · ${b.netName}` : b.netName]
            : ["@", "", `direct · ${b.netName}`];
    const it: Item = {
      key: `b:${bufferKey(id)}`,
      glyph,
      icon,
      label: b.dto.title,
      hint,
      unread: b.dto.unread,
      mentions: b.mentions,
      target: { kind: "buffer", key: bufferKey(id) },
      section: "buffers",
      kbd: kbdFor(b.num),
      num: b.num,
      network: id.kind === "status" ? undefined : id.network,
    };
    cands.push([it, chanKey(it.label, text)]);
  }

  if (scope === "channels" || (scope === "all" && !empty)) {
    for (const c of src.listed) {
      if (c.joined) continue;
      cands.push([
        {
          key: `j:${c.network}:${c.name}`,
          glyph: "+",
          icon: "plus",
          label: c.name,
          hint: c.topic ? `join · ${c.netName} · ${c.topic}` : `join · ${c.netName}`,
          unread: 0,
          mentions: 0,
          target: { kind: "join", network: c.network, name: c.name },
          section: "directory",
          network: c.network,
        },
        chanKey(c.name, text),
      ]);
    }
  }

  if ((scope === "all" || scope === "people") && !(scope === "all" && empty)) {
    for (const p of src.people) {
      const open = src.buffers.some((b) => b.dto.id.kind === "query" && b.dto.id.network === p.network && b.dto.title === p.nick);
      if (open) continue;
      cands.push([
        {
          key: `p:${p.network}:${p.nick}`,
          glyph: "@",
          icon: "envelope",
          label: p.nick,
          hint: `message · ${p.netName}`,
          unread: 0,
          mentions: 0,
          target: { kind: "person", network: p.network, nick: p.nick },
          section: "people",
          network: p.network,
        },
        p.nick,
      ]);
    }
  }

  if (scope === "commands") {
    for (const r of src.recents ?? []) {
      const name = r.line.replace(/^\//, "").split(/\s+/).slice(0, 2).join(" ");
      cands.push([
        {
          key: `r:${r.line}`,
          glyph: "↺",
          icon: "retry",
          label: r.line,
          hint: "you ran this",
          unread: 0,
          mentions: 0,
          target: { kind: "command", line: r.line, run: false },
          section: "recent",
          cmd: CATALOG.find((c) => c.name === name) ?? CATALOG.find((c) => c.name === name.split(" ")[0]),
        },
        r.line.slice(1),
      ]);
    }
  }

  if ((scope === "all" || scope === "commands") && !(scope === "all" && empty)) {
    for (const a of src.actions) {
      cands.push([
        {
          key: `a:${a.id}`,
          glyph: "›",
          icon: "forward",
          label: a.label,
          hint: a.hint,
          unread: 0,
          mentions: 0,
          target: { kind: "action", id: a.id },
          section: "app",
          kbd: ACTION_KEYS[a.id],
        },
        a.label,
      ]);
    }
    for (const c of CATALOG) {
      const run = c.args === "none";
      cands.push([
        {
          key: `c:${c.name}`,
          glyph: "/",
          icon: "",
          label: c.usage,
          hint: c.what,
          unread: 0,
          mentions: 0,
          target: { kind: "command", line: run ? `/${c.name}` : `/${c.name} `, run },
          section: "commands",
          kbd: COMMAND_KEYS[c.name],
          cmd: c,
        },
        c.name,
      ]);
    }
  }

  const tail: Item[] = [];
  if (scope === "all" && !empty && !/^\d+$/.test(text)) {
    tail.push({
      key: `s:${text}`,
      glyph: "⌕",
      icon: "search",
      label: `Search messages for “${text}”`,
      hint: `everything ${here()} holds`,
      unread: 0,
      mentions: 0,
      target: { kind: "search", query: text },
      section: "search",
      kbd: "⌘⇧F",
    });
  }

  if (empty) {
    // Nothing typed: what needs attention first (mentions, then unread), then in order.
    const v = cands.map(([i]) => i);
    if (scope !== "commands") {
      const rank = (i: Item) => (i.mentions === 0 ? 2 : 0) + (i.unread === 0 ? 1 : 0);
      v.sort((a, b) => rank(a) - rank(b));
    } else {
      // recents first, then the catalog
      v.sort((a, b) => Number(b.section === "recent") - Number(a.section === "recent"));
    }
    return [...lead, ...v].slice(0, LIMIT);
  }
  const scored: Array<[number, Item]> = [];
  for (const [it, key] of cands) {
    // A second word may name the network/description: `general jpod`.
    let s = fuzzyScore(text, key);
    if (s === null && text.includes(" ")) s = fuzzyScore(text, `${key} ${it.hint}`);
    if (s === null) continue;
    // Unscoped, jumping somewhere beats running something on a near tie.
    if (scope === "all" && (it.glyph === "/" || it.glyph === "›")) s -= COMMAND_PENALTY;
    // What you ran before wins a tie over the same command fresh.
    if (it.section === "recent") s += 0.5;
    scored.push([s, it]);
  }
  // Stable: equal scores keep buffers, then the directory, people, actions, commands.
  scored.sort((a, b) => b[0] - a[0]);
  return [...lead, ...scored.slice(0, LIMIT).map(([, i]) => i), ...tail].slice(0, LIMIT + lead.length + tail.length);
}

/** Remember a command line run from the palette (newest first, no repeats, at most 6). */
export function addRecent(recents: Array<{ line: string; at: number }>, line: string, at: number = Date.now()): Array<{ line: string; at: number }> {
  const l = line.trim();
  if (!l.startsWith("/")) return recents;
  return [{ line: l, at }, ...recents.filter((r) => r.line !== l)].slice(0, 6);
}
