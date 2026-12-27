import { describe, expect, it } from "vitest";
import type { ActivityDto, BufferRef } from "./api";
import { activityLabel, activityLines, applyActivity, dropBuffer, type ActivityMap } from "./activity";

const GEN: BufferRef = { kind: "channel", network: "n", id: "g" };
const OTHER: BufferRef = { kind: "channel", network: "n", id: "o" };
const ROOT = "ab".repeat(32);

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

  it("keeps the latest per bot and buffer, drops it on a clear", () => {
    const m: ActivityMap = {};
    applyActivity(m, act());
    applyActivity(m, act({ text: "reading" }));
    applyActivity(m, act({ member: "m-kelp", nick: "kelpbot" }));
    applyActivity(m, act({ buffer: OTHER, text: "elsewhere" }));
    expect(activityLines(m, GEN)).toEqual(["kelpbot is thinking…", "orcabot: reading…"]);
    applyActivity(m, act({ text: null }));
    expect(activityLines(m, GEN)).toEqual(["kelpbot is thinking…"]);
    dropBuffer(m, GEN);
    expect(activityLines(m, GEN)).toEqual([]);
    expect(activityLines(m, OTHER)).toEqual(["orcabot: elsewhere…"]);
  });

  it("shows a thread's line in that thread, and marks it in the channel", () => {
    const m: ActivityMap = {};
    applyActivity(m, act({ text: "looking it up", thread: ROOT }));
    expect(activityLines(m, GEN)).toEqual(["orcabot: looking it up… (in a thread)"]);
    expect(activityLines(m, GEN, ROOT)).toEqual(["orcabot: looking it up…"]);
    expect(activityLines(m, GEN, "cd".repeat(32))).toEqual([]);
  });
});
