import { describe, expect, it } from "vitest";
import { clampNickWidth, clampPanelWidth, NICK_WIDTH_MAX, NICK_WIDTH_MIN, nickWidthAfterDrag, panelWidthAfterDrag } from "./settings";

describe("nick column grip", () => {
  it("drags in whole characters, clamped to the backend's range", () => {
    expect(nickWidthAfterDrag(10, 0, 8)).toBe(10);
    expect(nickWidthAfterDrag(10, 16, 8)).toBe(12);
    expect(nickWidthAfterDrag(10, 3, 8)).toBe(10); // less than half a character: stays
    expect(nickWidthAfterDrag(10, 5, 8)).toBe(11); // more than half: rounds up
    expect(nickWidthAfterDrag(10, -40, 8)).toBe(NICK_WIDTH_MIN);
    expect(nickWidthAfterDrag(10, 4000, 8)).toBe(NICK_WIDTH_MAX);
  });

  it("ignores a bad character width instead of producing NaN", () => {
    expect(nickWidthAfterDrag(12, 40, 0)).toBe(12);
    expect(nickWidthAfterDrag(12, 40, NaN)).toBe(12);
    expect(clampNickWidth(99)).toBe(NICK_WIDTH_MAX);
    expect(clampNickWidth(1)).toBe(NICK_WIDTH_MIN);
  });
});

describe("panel dividers", () => {
  it("drags the sidebar rightwards to widen it, the thread column leftwards", () => {
    expect(panelWidthAfterDrag("sidebar_width", 248, 40, 1)).toBe(288);
    expect(panelWidthAfterDrag("sidebar_width", 248, -40, 1)).toBe(208);
    expect(panelWidthAfterDrag("thread_width", 468, -40, -1)).toBe(508);
    expect(panelWidthAfterDrag("thread_width", 468, 40, -1)).toBe(428);
    expect(panelWidthAfterDrag("sidebar_width", 248, 0.4, 1)).toBe(248);
  });

  it("stays within the backend's range and the room the conversation leaves", () => {
    expect(panelWidthAfterDrag("sidebar_width", 248, -900, 1)).toBe(180);
    expect(panelWidthAfterDrag("sidebar_width", 248, 900, 1)).toBe(480);
    expect(panelWidthAfterDrag("thread_width", 468, -9000, -1)).toBe(900);
    expect(panelWidthAfterDrag("sidebar_width", 248, 900, 1, 300)).toBe(300);
    // a tiny window: the minimum still wins over the room
    expect(clampPanelWidth("sidebar_width", 248, 100)).toBe(180);
    expect(clampPanelWidth("thread_width", 99999)).toBe(900);
  });
});
