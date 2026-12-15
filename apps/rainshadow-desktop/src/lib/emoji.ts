// Emoji by short name, for the composer (`:name` suggests, a finished `:name:` becomes the
// emoji) and the reaction picker's "other…" field. The list (emoji.data.json, from
// scripts/gen-emoji.py) holds each emoji with its short names: the GitHub/Slack shortcodes
// people type (`joy`, `+1`, `tada`) first, then its Unicode name as `snake_case`.

import data from "./emoji.data.json";

export type EmojiHit = { emoji: string; name: string };

const ENTRIES = data as string[][];
const BY_NAME = new Map<string, string>();
for (const [emoji, ...names] of ENTRIES) for (const n of names) BY_NAME.set(n, emoji!);

/** Characters a short name is made of (`+1`, `-1`, `t-rex`, `e-mail`). */
const NAME = "[a-z0-9_+\\-]";
/** The `:name` under construction before the caret: at least two characters, the colon
 *  starting a word (so `10:30` and `http://` never trigger). */
const TYPING = new RegExp(`(?:^|[\\s(\\[{"'])(:(${NAME}{2,}))$`, "i");
/** A finished `:name:` before the caret. */
const FINISHED = new RegExp(`(?:^|[\\s(\\[{"']):(${NAME}+):$`, "i");

/** The emoji for a short name (`joy` → 😂), or null. */
export function emojiFor(name: string): string | null {
  return BY_NAME.get(name.toLowerCase()) ?? null;
}

/**
 * Emoji whose names match `q`, best first: an exact name, then names that start with it,
 * then names with a word that starts with it (`fire` finds `camp_fire`), then anything that
 * contains it. Each emoji appears once, under its best-matching name.
 */
export function searchEmoji(q: string, limit = 8): EmojiHit[] {
  const needle = q.trim().toLowerCase();
  if (!needle) return [];
  const scored: Array<{ emoji: string; name: string; score: number; len: number; i: number }> = [];
  for (let i = 0; i < ENTRIES.length; i++) {
    const [emoji, ...names] = ENTRIES[i]!;
    let best: { name: string; score: number } | null = null;
    for (const name of names) {
      let score: number;
      if (name === needle) score = 0;
      else if (name.startsWith(needle)) score = 1;
      else if (name.includes(`_${needle}`)) score = 2;
      else if (name.includes(needle)) score = 3;
      else continue;
      if (!best || score < best.score) best = { name, score };
      if (score === 0) break;
    }
    if (best) scored.push({ emoji: emoji!, name: best.name, score: best.score, len: best.name.length, i });
  }
  scored.sort((a, b) => a.score - b.score || a.len - b.len || a.i - b.i);
  return scored.slice(0, limit).map(({ emoji, name }) => ({ emoji, name }));
}

/** The `:name` being typed before `caret` in `text`, or null when there isn't one. */
export function emojiQueryAt(text: string, caret: number): { start: number; query: string } | null {
  const m = TYPING.exec(text.slice(0, caret));
  if (!m) return null;
  return { start: caret - m[1]!.length, query: m[2]! };
}

/**
 * A `:name:` that was just finished before `caret`, as the range to replace and the emoji
 * to put there; null when the name isn't one we know (`10:30:` stays as typed).
 */
export function shortcodeAt(text: string, caret: number): { start: number; end: number; emoji: string } | null {
  const m = FINISHED.exec(text.slice(0, caret));
  if (!m) return null;
  const emoji = emojiFor(m[1]!);
  if (!emoji) return null;
  return { start: caret - m[1]!.length - 2, end: caret, emoji };
}
