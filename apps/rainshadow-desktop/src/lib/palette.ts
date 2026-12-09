// The ⌘K command palette's listing and ranking: a port of the TUI's palette
// (crates/rainshadow-tui/src/palette.rs) on the shared catalog and fuzzy score
// (rainshadow_commands::palette). Pure: the component feeds it state and acts on the choice.

import { bufferKey, type BufferDto } from "./api";
import { fuzzyScore } from "./format";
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
  | { kind: "action"; id: string };

export interface Item {
  /** Unique, for keyed lists. */
  key: string;
  glyph: string;
  label: string;
  hint: string;
  unread: number;
  mentions: number;
  target: Target;
}

export interface Sources {
  /** Buffers in sidebar order, status included. */
  buffers: Array<{ dto: BufferDto; mentions: number; netName: string }>;
  /** Members of every network, without me. */
  people: Array<{ network: string; netName: string; nick: string }>;
  /** Open channels in every network's directory. */
  listed: Array<{ network: string; netName: string; name: string; topic: string }>;
  /** App actions that aren't slash commands (dialogs). */
  actions: Array<{ id: string; label: string; hint: string }>;
}

/** What a channel is matched on: without its `#` unless the query has one. */
function chanKey(name: string, text: string): string {
  return text.startsWith("#") ? name : name.replace(/^#+/, "");
}

export function paletteItems(src: Sources, query: string): Item[] {
  const [scope, raw] = scopeOf(query);
  const text = raw.trim();
  // `#` alone hasn't narrowed anything beyond the scope yet.
  const empty = text.replace(/^#+/, "") === "";
  const cands: Array<[Item, string]> = [];

  for (const b of src.buffers) {
    const id = b.dto.id;
    const keep = scope === "all" || (id.kind === "channel" && scope === "channels") || (id.kind === "query" && scope === "people");
    if (!keep) continue;
    const [glyph, hint] =
      id.kind === "status"
        ? ["◆", "global notices"]
        : id.kind === "network"
          ? ["◆", "network"]
          : id.kind === "channel"
            ? [b.dto.invite_only ? "🔒" : "#", b.netName]
            : ["●", `DM · ${b.netName}`];
    const it: Item = {
      key: `b:${bufferKey(id)}`,
      glyph,
      label: b.dto.title,
      hint,
      unread: b.dto.unread,
      mentions: b.mentions,
      target: { kind: "buffer", key: bufferKey(id) },
    };
    cands.push([it, chanKey(it.label, text)]);
  }

  if (scope === "channels" || (scope === "all" && !empty)) {
    for (const c of src.listed) {
      const joined = src.buffers.some((b) => b.dto.id.kind === "channel" && b.dto.id.network === c.network && b.dto.id.name === c.name);
      if (joined) continue;
      cands.push([
        {
          key: `j:${c.network}:${c.name}`,
          glyph: "+",
          label: c.name,
          hint: c.topic ? `join · ${c.netName} · ${c.topic}` : `join · ${c.netName}`,
          unread: 0,
          mentions: 0,
          target: { kind: "join", network: c.network, name: c.name },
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
          label: p.nick,
          hint: `start a DM · ${p.netName}`,
          unread: 0,
          mentions: 0,
          target: { kind: "person", network: p.network, nick: p.nick },
        },
        p.nick,
      ]);
    }
  }

  if ((scope === "all" || scope === "commands") && !(scope === "all" && empty)) {
    for (const a of src.actions) {
      cands.push([
        { key: `a:${a.id}`, glyph: "›", label: a.label, hint: a.hint, unread: 0, mentions: 0, target: { kind: "action", id: a.id } },
        a.label,
      ]);
    }
    for (const c of CATALOG) {
      const run = c.args === "none";
      cands.push([
        {
          key: `c:${c.name}`,
          glyph: "/",
          label: c.usage,
          hint: c.what,
          unread: 0,
          mentions: 0,
          target: { kind: "command", line: run ? `/${c.name}` : `/${c.name} `, run },
        },
        c.name,
      ]);
    }
  }

  if (empty) {
    // Nothing typed: what needs attention first (mentions, then unread), then in order.
    const v = cands.map(([i]) => i);
    if (scope !== "commands") {
      const rank = (i: Item) => (i.mentions === 0 ? 2 : 0) + (i.unread === 0 ? 1 : 0);
      v.sort((a, b) => rank(a) - rank(b));
    }
    return v.slice(0, LIMIT);
  }
  const scored: Array<[number, Item]> = [];
  for (const [it, key] of cands) {
    // A second word may name the network/description: `general corvidae`.
    let s = fuzzyScore(text, key);
    if (s === null && text.includes(" ")) s = fuzzyScore(text, `${key} ${it.hint}`);
    if (s === null) continue;
    // Unscoped, jumping somewhere beats running something on a near tie.
    if (scope === "all" && (it.glyph === "/" || it.glyph === "›")) s -= COMMAND_PENALTY;
    scored.push([s, it]);
  }
  // Stable: equal scores keep buffers, then the directory, people, actions, commands.
  scored.sort((a, b) => b[0] - a[0]);
  return scored.slice(0, LIMIT).map(([, i]) => i);
}
