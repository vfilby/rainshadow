// The shell's pure parts (REDESIGN §2, §5): network colours, the keymap (one table for the
// keys sheet and the handler), the sidebar's unread rules and the "for you" list. No Svelte,
// no backend, so it's unit-tested on its own.

import type { BufferDto, BufferRef, ChatLineDto, ForYouItemDto, NotifyLevelDto } from "../api";
import { bufferKey } from "../api";
import { here, isMac } from "../platform";

// ---------------------------------------------------------------------------------------
// Network colours (nav P5): picked on this device, never sent. Hues from the nick ramp that
// aren't alpenglow ("you") or red rock ("failed").

export const NETWORK_PALETTE = [
  { slot: 0, name: "glacier" },
  { slot: 1, name: "sage" },
  { slot: 7, name: "dusk" },
  { slot: 9, name: "juniper" },
  { slot: 3, name: "columbine" },
  { slot: 11, name: "twilight" },
  { slot: 2, name: "ochre" },
] as const;

/** FNV-1a over the id: a stable default colour for a network nobody picked one for. */
function fnv(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h;
}

/** The nick-ramp slot for a network: the user's pick, else the next unused one in order. */
export function networkSlot(id: string, picked: Record<string, number>, order: string[] = []): number {
  const p = picked[id];
  if (p !== undefined) return p;
  // Networks without a pick take palette entries in creation order, skipping picked ones,
  // so two networks never start out the same colour.
  const taken = new Set(Object.values(picked));
  const free = NETWORK_PALETTE.map((c) => c.slot).filter((s) => !taken.has(s));
  const i = order.filter((n) => picked[n] === undefined).indexOf(id);
  if (i >= 0 && free.length > 0) return free[i % free.length]!;
  return NETWORK_PALETTE[fnv(id) % NETWORK_PALETTE.length]!.slot;
}

export function networkColorVar(slot: number): string {
  return `var(--nick-${slot})`;
}

// ---------------------------------------------------------------------------------------
// The keymap (keys P8, REDESIGN §5). One table: the keys sheet renders it, and `matchKey`
// reads the `id`s the window handler acts on. Shortcuts match `KeyboardEvent.code` so ⌥A
// works on any layout; ⌥+letter types (å) while the composer has text. `mac` holds the Mac
// glyphs; the sheet renders them through `platform.keys`, which spells them Ctrl+Shift+L on
// Windows and Linux.

export type KeyId =
  | "palette"
  | "catch_up"
  | "buffer_n"
  | "back"
  | "forward"
  | "next_for_you"
  | "previous_buffer"
  | "regions"
  | "arrange"
  | "select_line"
  | "complete"
  | "history"
  | "edit_last"
  | "file_line"
  | "who_can_read"
  | "density"
  | "msgids"
  | "find"
  | "search_all"
  | "keys"
  | "settings"
  | "zoom"
  | "close";

export interface KeyRow {
  id: KeyId;
  section: "move around" | "lines" | "panels";
  /** A function where the wording depends on the platform ("this Mac"). */
  what: string | (() => string);
  mac: string[];
  terminal: string[];
  command: string[];
  /** Marked in the sheet: new in this version, or means something else than before. */
  change?: "new" | "changed";
}

export const KEYS: KeyRow[] = [
  { id: "palette", section: "move around", what: "jump to or run anything", mac: ["⌘K"], terminal: ["Ctrl-K"], command: ["12", "#chan", "@nick", "/cmd"] },
  { id: "catch_up", section: "move around", what: "Catch-up: what happened, what needs you", mac: ["⌘0"], terminal: ["Alt-0"], command: ["/catchup"], change: "new" },
  { id: "buffer_n", section: "move around", what: "buffer by number", mac: ["⌘1", "…", "⌘9"], terminal: ["Alt-1", "…", "Alt-9"], command: ["/buffer 12"] },
  { id: "next_for_you", section: "move around", what: "next thing for you (mentions, DMs, replies)", mac: ["⌥A"], terminal: ["Alt-A"], command: ["/next"], change: "changed" },
  { id: "previous_buffer", section: "move around", what: "back to the buffer you were just in", mac: ["⌥⇥"], terminal: ["Alt-<"], command: ["/back"], change: "new" },
  { id: "back", section: "move around", what: "back / forward through where you've been", mac: ["⌘[", "⌘]"], terminal: [], command: [], change: "changed" },
  { id: "regions", section: "move around", what: "move between sidebar, messages and composer", mac: ["F6"], terminal: [], command: [], change: "new" },
  { id: "arrange", section: "move around", what: "move this channel (or network) up or down in your sidebar; drag to rearrange", mac: ["⌥⌘↑", "⌥⌘↓"], terminal: ["Alt-Shift-↑", "Alt-Shift-↓"], command: ["/move", "/section"], change: "new" },
  { id: "select_line", section: "lines", what: "select a line, then r reply · t thread · + react · e edit · y copy id · u unread · i why", mac: ["⌥↑", "⌥↓"], terminal: ["Alt-↑", "Alt-↓"], command: ["/reply", "/thread", "/react", "/edit", "/why"], change: "changed" },
  { id: "file_line", section: "lines", what: "on a selected file line: s save to Downloads · o open · on a line with a link: o open it in the browser", mac: ["s", "o"], terminal: ["s", "o"], command: ["/save", "/open"], change: "new" },
  { id: "complete", section: "lines", what: "complete a nick, #channel, /command or :emoji", mac: ["⇥"], terminal: ["Tab"], command: [] },
  { id: "history", section: "lines", what: "input history (in an empty composer)", mac: ["↑", "↓"], terminal: ["↑", "↓"], command: [], change: "changed" },
  { id: "edit_last", section: "lines", what: "edit your last message", mac: ["⌥↑", "e"], terminal: ["Alt-↑", "e"], command: ["/edit"] },
  { id: "who_can_read", section: "panels", what: "who can read this: members, files, settings", mac: ["⌘⇧L"], terminal: ["F3"], command: ["/names"] },
  { id: "density", section: "panels", what: "Letter or Log layout", mac: ["⌘⇧D"], terminal: [], command: [], change: "new" },
  { id: "msgids", section: "panels", what: "message ids", mac: ["⌘⇧M"], terminal: ["F2"], command: ["/ids"] },
  { id: "find", section: "panels", what: "find in this buffer", mac: ["⌘F"], terminal: [], command: ["/search"] },
  { id: "search_all", section: "panels", what: () => `search everything on ${here()}`, mac: ["⌘⇧F"], terminal: [], command: ["/search"], change: "new" },
  { id: "keys", section: "panels", what: "this sheet", mac: ["⌘/"], terminal: [], command: ["/help"], change: "new" },
  { id: "settings", section: "panels", what: "settings", mac: ["⌘,"], terminal: [], command: ["/set"] },
  { id: "zoom", section: "panels", what: "text size: bigger, smaller (Settings → Text size resets it)", mac: ["⌘=", "⌘-"], terminal: [], command: [], change: "new" },
  { id: "close", section: "panels", what: "close the topmost thing", mac: ["esc"], terminal: ["Esc"], command: [] },
];

export type ShortcutAction =
  | { kind: "palette" }
  | { kind: "catch_up" }
  | { kind: "buffer"; n: number }
  | { kind: "back" }
  | { kind: "forward" }
  | { kind: "next_for_you" }
  | { kind: "previous_buffer" }
  | { kind: "regions"; back: boolean }
  | { kind: "arrange"; up: boolean }
  | { kind: "who_can_read" }
  | { kind: "density" }
  | { kind: "msgids" }
  | { kind: "find" }
  | { kind: "search_all" }
  | { kind: "keys" }
  | { kind: "settings" }
  | { kind: "new_network" }
  | { kind: "join_network" }
  | { kind: "invite" }
  | { kind: "new_channel" }
  | { kind: "zoom_in" }
  | { kind: "zoom_out" };

type KeyLike = Pick<KeyboardEvent, "code" | "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">;

/**
 * The platform modifier is down: ⌘ on a Mac, Ctrl elsewhere. A Mac also takes Ctrl, so the
 * mock in a browser on Linux (Playwright's ControlOrMeta) behaves the same; off a Mac the
 * meta key is the OS's (Win) and is never a rainshadow shortcut.
 */
export function platformMod(e: Pick<KeyboardEvent, "metaKey" | "ctrlKey">): boolean {
  return isMac() ? e.metaKey || e.ctrlKey : e.ctrlKey;
}

/**
 * The global shortcut a key event means, or null. `composing` = focus is in a text field
 * that holds text: then ⌥+letter is left to type (å on a Swedish layout), while ⌘ shortcuts
 * and ⌥⇥ still act. Matches `code` (physical key), so layouts don't move the shortcuts.
 * None of the ⌘/Ctrl+letter shortcuts here are A, C, V, X or Z, so Windows editing keys
 * in the composer are untouched.
 */
export function matchKey(e: KeyLike, composing: boolean): ShortcutAction | null {
  const mod = platformMod(e);
  const code = e.code;
  if (e.key === "F6" || code === "F6") return { kind: "regions", back: e.shiftKey };
  if (e.altKey && !mod && code === "Tab") return { kind: "previous_buffer" };
  if (e.altKey && !mod && !e.shiftKey && code === "KeyA") return composing ? null : { kind: "next_for_you" };
  if (mod && e.altKey && !e.shiftKey && (code === "ArrowUp" || code === "ArrowDown")) return { kind: "arrange", up: code === "ArrowUp" };
  if (!mod || e.altKey) return null;
  const digit = /^Digit([0-9])$/.exec(code)?.[1];
  if (digit !== undefined && !e.shiftKey) return digit === "0" ? { kind: "catch_up" } : { kind: "buffer", n: Number(digit) };
  if (e.shiftKey) {
    switch (code) {
      case "KeyL":
        return { kind: "who_can_read" };
      case "KeyD":
        return { kind: "density" };
      case "KeyM":
        return { kind: "msgids" };
      case "KeyF":
        return { kind: "search_all" };
      case "Equal": // ⌘+ is ⇧ on the = key
        return { kind: "zoom_in" };
    }
    return null;
  }
  switch (code) {
    case "KeyK":
      return { kind: "palette" };
    case "BracketLeft":
      return { kind: "back" };
    case "BracketRight":
      return { kind: "forward" };
    case "Slash":
      return { kind: "keys" };
    case "Comma":
      return { kind: "settings" };
    case "KeyF":
      return { kind: "find" };
    case "KeyN":
      return { kind: "new_network" };
    case "KeyJ":
      return { kind: "join_network" };
    case "KeyI":
      return { kind: "invite" };
    case "KeyT":
      return { kind: "new_channel" };
    // ⌘= (⌘+ on the same key) and ⌘-, with the numpad's + and -: text size (View › Zoom).
    case "Equal":
    case "NumpadAdd":
      return { kind: "zoom_in" };
    case "Minus":
    case "NumpadSubtract":
      return { kind: "zoom_out" };
  }
  return null;
}

// ---------------------------------------------------------------------------------------
// Sidebar marks (REDESIGN §0 "Unread counts"): counts only for for-you items; ordinary
// unread is a bold name and a dot; quiet buffers dim with no dot.

export type Mark = { kind: "count"; n: number } | { kind: "dot" } | { kind: "none" };

/** The sidebar mark of a buffer: the core's for-you count (C14; 0 for quiet buffers), else
 *  a dot for unread lines unless the buffer is quiet. Network buffers never get a dot. */
export function sidebarMark(b: Pick<BufferDto, "id" | "unread" | "for_you">, notify: NotifyLevelDto): Mark {
  if (b.for_you > 0 && notify !== "quiet") return { kind: "count", n: b.for_you };
  if (b.unread > 0 && notify !== "quiet" && b.id.kind !== "network") return { kind: "dot" };
  return { kind: "none" };
}

// ---------------------------------------------------------------------------------------
// For you (nav P3): DMs, mentions, replies to me, followed threads, each with its reason.

export type ForYouReason = "direct" | "mention" | "reply" | "followed" | "highlight";

export interface ForYouItem {
  /** Stable key (buffer, or buffer + thread root). */
  key: string;
  network: string;
  buffer: BufferRef;
  reason: ForYouReason;
  /** `blackberry`, `#general`, or the thread's first words. */
  title: string;
  /** Where it is, for the dim suffix: `direct`, `#general`, `lpod`. */
  where: string;
  /** The newest line that put it here (one line of context). */
  line: ChatLineDto | null;
  /** The lines a Catch-up card shows, oldest first (may be empty before they're loaded). */
  lines: ChatLineDto[];
  count: number;
  ts_ms: number;
  /** Thread root msgid, for replies and followed threads. */
  root: string | null;
}

export function reasonText(it: Pick<ForYouItem, "reason" | "count">): string {
  const n = it.count;
  switch (it.reason) {
    case "direct":
      return n > 1 ? `${n} direct messages` : "direct message";
    case "mention":
      return n > 1 ? `mentioned you ${n} times` : "mentioned you";
    case "highlight":
      return "a word you follow";
    case "reply":
      return n > 1 ? `${n} replies to you` : "replied to you";
    case "followed":
      return n > 1 ? `${n} new replies in a thread you follow` : "1 new reply in a thread you follow";
  }
}

const RANK: Record<ForYouReason, number> = { direct: 0, mention: 1, highlight: 2, reply: 3, followed: 4 };

/** Newest first; DMs and mentions before thread news on a tie. */
export function sortForYou(items: ForYouItem[]): ForYouItem[] {
  return [...items].sort((a, b) => b.ts_ms - a.ts_ms || RANK[a.reason] - RANK[b.reason]);
}

export function forYouKey(buffer: BufferRef, root: string | null = null): string {
  return root ? `${bufferKey(buffer)}#${root}` : bufferKey(buffer);
}

function reasonOf(r: ForYouItemDto["reason"]): ForYouReason {
  switch (r.kind) {
    case "direct":
      return "direct";
    case "mention":
      return "mention";
    case "highlight":
      return "highlight";
    case "reply_to_me":
      return "reply";
    case "followed_thread":
      return "followed";
  }
}

/** What a buffer is called and where it lives (null: don't show it). */
export type Describe = (b: BufferRef) => { title: string; network: string; networkName: string } | null;

/**
 * The core's for-you lines (C14, newest first) grouped the way For you and Catch-up show
 * them: one item per buffer (DMs, mentions, highlights, replies to me) and one per followed
 * thread. The strongest reason names the item; the newest three lines come along.
 */
export function groupForYou(
  items: ForYouItemDto[],
  describe: Describe,
  rootTitle: (b: BufferRef, root: string) => string,
): ForYouItem[] {
  const by = new Map<string, ForYouItem>();
  for (const it of items) {
    const b = it.line.buffer;
    const d = describe(b);
    if (!d || b.kind === "status") continue;
    const reason = reasonOf(it.reason);
    const root = it.reason.kind === "followed_thread" ? it.reason.root : null;
    const key = forYouKey(b, root);
    const cur = by.get(key);
    if (!cur) {
      by.set(key, {
        key,
        network: d.network,
        buffer: b,
        reason,
        title: root ? rootTitle(b, root) : d.title,
        where: b.kind === "query" ? "direct" : root ? d.title : d.networkName,
        line: it.line,
        lines: [it.line],
        count: 1,
        ts_ms: it.line.ts_ms,
        root,
      });
      continue;
    }
    cur.count++;
    if (RANK[reason] < RANK[cur.reason]) cur.reason = reason;
    if (it.line.ts_ms > cur.ts_ms) {
      cur.ts_ms = it.line.ts_ms;
      cur.line = it.line;
    }
    cur.lines.push(it.line);
  }
  for (const v of by.values()) v.lines = v.lines.sort((a, b) => a.ts_ms - b.ts_ms).slice(-3);
  return sortForYou([...by.values()]);
}

/** Up to `max` rows for the sidebar and how many more wait in Catch-up. */
export function forYouRows(items: ForYouItem[], max = 4): { rows: ForYouItem[]; more: number } {
  const s = sortForYou(items);
  return { rows: s.slice(0, max), more: Math.max(0, s.length - max) };
}

// ---------------------------------------------------------------------------------------
// Offline (REDESIGN §8): no banner for short outages.

/** How long a server must be out of reach before the banner shows. */
export const BANNER_AFTER_MS = 120_000;

/** Errors that won't clear on their own: show the banner at once. */
export function hardFailure(text: string | null | undefined): boolean {
  return !!text && /refused|unauthori[sz]ed|bad (invite |creation )?link|certificate|tls|forbidden|gone for good/i.test(text);
}

export function showBanner(o: { offlineSince: number | null; now: number; lastError: string | null }): boolean {
  if (o.offlineSince === null) return false;
  if (hardFailure(o.lastError)) return true;
  return o.now - o.offlineSince >= BANNER_AFTER_MS;
}

/** "clear · 2 networks", "rain over jpod · 1 waiting". */
export function horizonText(o: { networks: number; down: string[]; queued: number }): string {
  if (o.networks === 0) return "no networks yet";
  if (o.down.length === 0) return `clear · ${o.networks} ${o.networks === 1 ? "network" : "networks"}`;
  const where = o.down.length === 1 ? o.down[0]! : `${o.down[0]} +${o.down.length - 1}`;
  return `rain over ${where}${o.queued > 0 ? ` · ${o.queued} waiting` : ""}`;
}

// ---------------------------------------------------------------------------------------
// Title bar (nav P6, trust P4).

/** `open · 5 can read`, `secret · 4 can read`, `direct · blackberry`. */
export function kindPill(o: { kind: BufferRef["kind"]; closed: boolean; inviteOnly: boolean; members: number | null; peer?: string }): string | null {
  if (o.kind === "query") return `direct · ${o.peer ?? ""}`;
  if (o.kind !== "channel") return null;
  const word = o.closed ? "secret" : o.inviteOnly ? "invite" : "open";
  return o.members === null ? word : `${word} · ${o.members} can read`;
}

/** Up to `max` roster names in order, else "ruffles, scarlet +6". */
export function rosterNames<T extends { nick: string; op: boolean }>(ms: T[], max = 8): { shown: T[]; more: number } {
  const sorted = [...ms].sort((a, b) => Number(b.op) - Number(a.op) || a.nick.toLowerCase().localeCompare(b.nick.toLowerCase()));
  if (sorted.length <= max) return { shown: sorted, more: 0 };
  return { shown: sorted.slice(0, 2), more: sorted.length - 2 };
}

/** "18:44", "yesterday 21:14", "3 Dec". For "last spoke" and for-you rows. */
export function whenText(ms: number, now: number = Date.now()): string {
  const d = new Date(ms);
  const n = new Date(now);
  const hm = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(n) - day(d)) / 86_400_000);
  if (diff === 0) return hm;
  if (diff === 1) return `yesterday ${hm}`;
  return d.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}
