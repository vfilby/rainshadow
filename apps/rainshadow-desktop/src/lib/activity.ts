// Bots' activity lines (SPEC §8.13): "orcabot is thinking…" / "orcabot: searching email…",
// shown dimmed in the composer's hints row. Memory only; the core sends a clear for each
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

/** What a composer in `buffer` shows: in a thread (`root`), that thread's lines; in the
 *  channel, all of them, the ones working in a thread marked so. Sorted by nick. */
export function activityLines(map: ActivityMap, buffer: BufferRef, root: string | null = null): string[] {
  const prefix = `${bufferKey(buffer)}|`;
  return Object.entries(map)
    .filter(([k]) => k.startsWith(prefix))
    .map(([, a]) => a)
    .filter((a) => root === null || a.thread === root)
    .sort((x, y) => x.nick.localeCompare(y.nick))
    .map((a) => (root === null && a.thread ? `${activityLabel(a)} (in a thread)` : activityLabel(a)));
}
