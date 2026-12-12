import { describe, expect, it } from "vitest";
import { isNewer, parseVersion } from "./version";

describe("version", () => {
  it("parses X.Y.Z with or without v and a tail", () => {
    expect(parseVersion("0.2.31")).toEqual([0, 2, 31]);
    expect(parseVersion("v1.10.2")).toEqual([1, 10, 2]);
    expect(parseVersion("0.2.31 (abc123)")).toEqual([0, 2, 31]);
    expect(parseVersion("0.2")).toBeNull();
    expect(parseVersion(null)).toBeNull();
  });

  it("compares numerically", () => {
    expect(isNewer("0.2.10", "0.2.9")).toBe(true);
    expect(isNewer("0.3.0", "0.2.99")).toBe(true);
    expect(isNewer("0.2.9", "0.2.10")).toBe(false);
    expect(isNewer("0.2.9", "0.2.9")).toBe(false);
    expect(isNewer("0.2.9", null)).toBe(false);
    expect(isNewer(undefined, "0.2.9")).toBe(false);
  });
});
