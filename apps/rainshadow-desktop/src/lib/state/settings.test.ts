import { describe, expect, it } from "vitest";
import { clampNickWidth, NICK_WIDTH_MAX, NICK_WIDTH_MIN, nickWidthAfterDrag } from "./settings";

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
