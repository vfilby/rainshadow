import { describe, expect, it } from "vitest";
import type { ActivityDto, BufferRef } from "./api";
import { activityLabel, applyActivity, dropBuffer, placeActivity, threadActivity, type ActivityMap, type ShownLine } from "./activity";

const GEN: BufferRef = { kind: "channel", network: "n", id: "g" };
const OTHER: BufferRef = { kind: "channel", network: "n", id: "o" };
const ROOT = "ab".repeat(32);

const REPLY = "cd".repeat(32);
const LATER = "ef".repeat(32);
/** A shown top-level message (its own root). */
const top = (id: string): ShownLine => ({ id, root: id });

function act(o: Partial<ActivityDto> = {}): ActivityDto {
  return { buffer: GEN, member: "m-orca", nick: "orcabot", text: "", thread: null, expires_ms: 1, ...o };
}

describe("bot activity", () => {
  it("labels a plain thinking and the bot's own words", () => {
    expect(activityLabel(act())).toBe("orcabot is thinking…");
    expect(activityLabel(act({ text: "searching email" }))).toBe("orcabot: searching email…");
    expect(activityLabel(act({ text: "searching email…" }))).toBe("orcabot: searching email…");
    expect(activityLabel(act({ text: "loading..." }))).toBe("orcabot: loading…");
    expect(activityLabel(act({ text: "  " }))).toBe("orcabot is thinking…");
  });

  it("keeps one line per bot per buffer, sorted by nick, and a clear drops it", () => {
    const m: ActivityMap = {};
    applyActivity(m, act());
    applyActivity(m, act({ text: "reading" }));
    applyActivity(m, act({ member: "m-kelp", nick: "kelpbot" }));
    applyActivity(m, act({ buffer: OTHER, text: "elsewhere" }));
    const none: ShownLine[] = [];
    expect(placeActivity(m, GEN, none).bottom).toEqual([{ text: "kelpbot is thinking… · orcabot: reading…", thread: null }]);
    applyActivity(m, act({ text: null }));
    expect(placeActivity(m, GEN, none).bottom).toEqual([{ text: "kelpbot is thinking…", thread: null }]);
    dropBuffer(m, GEN);
    expect(placeActivity(m, GEN, none)).toEqual({ inline: new Map(), bottom: [] });
    expect(placeActivity(m, OTHER, none).bottom).toEqual([{ text: "orcabot: elsewhere…", thread: null }]);
  });

  it("puts a line under the message it answers when that message is shown", () => {
    const m: ActivityMap = {};
    applyActivity(m, act({ text: "looking it up", thread: ROOT }));
    applyActivity(m, act({ member: "m-kelp", nick: "kelpbot", thread: ROOT }));
    applyActivity(m, act({ member: "m-sea", nick: "seabot" }));
    const p = placeActivity(m, GEN, [top(ROOT), top("ef".repeat(32))]);
    expect([...p.inline]).toEqual([[ROOT, "kelpbot is thinking… · orcabot: looking it up…"]]);
    expect(p.bottom).toEqual([{ text: "seabot is thinking…", thread: null }]);
  });

  it("falls back to the bottom, marked and openable, when that message isn't loaded", () => {
    const m: ActivityMap = {};
    applyActivity(m, act({ text: "looking it up", thread: ROOT }));
    applyActivity(m, act({ member: "m-sea", nick: "seabot" }));
    const p = placeActivity(m, GEN, [top("ef".repeat(32))]);
    expect(p.inline.size).toBe(0);
    expect(p.bottom).toEqual([
      { text: "seabot is thinking…", thread: null },
      { text: "orcabot: looking it up… (in a thread)", thread: ROOT },
    ]);
  });

  it("anchors under the newest shown message of that thread", () => {
    const m: ActivityMap = {};
    applyActivity(m, act({ text: "looking it up", thread: ROOT }));
    const reply = { id: REPLY, root: ROOT };
    // root only: under the root
    expect([...placeActivity(m, GEN, [top(ROOT), top(LATER)]).inline]).toEqual([[ROOT, "orcabot: looking it up…"]]);
    // root and a newer reply: under the reply, even with an unrelated message after it
    const both = placeActivity(m, GEN, [top(ROOT), reply, top(LATER)]);
    expect([...both.inline]).toEqual([[REPLY, "orcabot: looking it up…"]]);
    expect(both.bottom).toEqual([]);
    // only the reply (its root not loaded): under the reply
    expect([...placeActivity(m, GEN, [reply, top(LATER)]).inline]).toEqual([[REPLY, "orcabot: looking it up…"]]);
    // none of the thread shown: the bottom, marked
    const none = placeActivity(m, GEN, [top(LATER)]);
    expect(none.inline.size).toBe(0);
    expect(none.bottom).toEqual([{ text: "orcabot: looking it up… (in a thread)", thread: ROOT }]);
  });

  it("shows a thread only its own lines, unmarked", () => {
    const m: ActivityMap = {};
    applyActivity(m, act({ text: "looking it up", thread: ROOT }));
    applyActivity(m, act({ member: "m-sea", nick: "seabot" }));
    applyActivity(m, act({ member: "m-kelp", nick: "kelpbot", thread: "cd".repeat(32) }));
    expect(threadActivity(m, GEN, ROOT)).toEqual(["orcabot: looking it up…"]);
    expect(threadActivity(m, GEN, "ef".repeat(32))).toEqual([]);
    expect(threadActivity(m, OTHER, ROOT)).toEqual([]);
  });
});
