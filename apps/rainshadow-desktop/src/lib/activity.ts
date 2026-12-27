// Bots' activity lines (SPEC §8.13): "orcabot is thinking…" / "orcabot: searching email…",
// shown dimmed with the message being answered: under it in the message list, at the bottom
// of its thread, at the bottom of the list when there's none. Memory only; the core sends a clear for each
// line when it lapses, so nothing here keeps time.

import type { ActivityDto, BufferRef } from "./api";
import { bufferKey } from "./api";

/** Activity lines by `<bufferKey>|<member>`. */
export type ActivityMap = Record<string, ActivityDto>;

export function activityKey(a: Pick<ActivityDto, "buffer" | "member">): string {
  return `${bufferKey(a.buffer)}|${a.member}`;
}

/** Apply one `activity` event: a set replaces that bot's line, a clear (`text: null`) drops it. */
export function applyActivity(map: ActivityMap, a: ActivityDto): void {
  const k = activityKey(a);
  if (a.text === null) delete map[k];
  else map[k] = a;
}

/** Drop every line in a buffer (it closed). */
export function dropBuffer(map: ActivityMap, buffer: BufferRef): void {
  const prefix = `${bufferKey(buffer)}|`;
  for (const k of Object.keys(map)) if (k.startsWith(prefix)) delete map[k];
}

/** "orcabot is thinking…" for an empty text, else "orcabot: <text>…". */
export function activityLabel(a: Pick<ActivityDto, "nick" | "text">): string {
  const t = (a.text ?? "").trim().replace(/[….]+$/u, "").trimEnd();
  return t ? `${a.nick}: ${t}…` : `${a.nick} is thinking…`;
}

function inBuffer(map: ActivityMap, buffer: BufferRef): ActivityDto[] {
  const prefix = `${bufferKey(buffer)}|`;
  return Object.entries(map)
    .filter(([k]) => k.startsWith(prefix))
    .map(([, a]) => a)
    .sort((x, y) => x.nick.localeCompare(y.nick));
}

/** What the bottom of thread `root` shows: the bots working in it. Sorted by nick. */
export function threadActivity(map: ActivityMap, buffer: BufferRef, root: string): string[] {
  return inBuffer(map, buffer)
    .filter((a) => a.thread === root)
    .map(activityLabel);
}

/** Where the message list shows its bots at work. */
export type ActivityPlacement = {
  /** Under the message being answered, by its id ("a · b" when several). */
  inline: Map<string, string>;
  /** At the bottom of the list: the ones answering no message (`thread: null`), then one row
   *  per thread whose message isn't shown, marked so; clicking one opens that thread. */
  bottom: { text: string; thread: string | null }[];
};

/** Place `buffer`'s lines in a message list showing the messages `shown` (by id). */
export function placeActivity(map: ActivityMap, buffer: BufferRef, shown: ReadonlySet<string>): ActivityPlacement {
  const inline = new Map<string, string[]>();
  const loose: string[] = [];
  const missing = new Map<string, string[]>();
  for (const a of inBuffer(map, buffer)) {
    const into = a.thread === null ? null : shown.has(a.thread) ? inline : missing;
    if (into === null) loose.push(activityLabel(a));
    else into.set(a.thread!, [...(into.get(a.thread!) ?? []), activityLabel(a)]);
  }
  const bottom: ActivityPlacement["bottom"] = [];
  if (loose.length) bottom.push({ text: loose.join(" · "), thread: null });
  for (const [thread, labels] of missing) bottom.push({ text: `${labels.join(" · ")} (in a thread)`, thread });
  return { inline: new Map([...inline].map(([id, labels]) => [id, labels.join(" · ")])), bottom };
}
