import { afterEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./api";
import { MOON_PNG } from "./api/fixtures";
import { AVATAR_TINTS, avatarTint, avatarTintIndex, avatarUrl, resetAvatarCache } from "./avatar";

describe("avatarTintIndex", () => {
  it("is FNV-1a 32-bit over the UTF-8 ID, mod 8 (same values as iOS and Android)", () => {
    expect(avatarTintIndex("")).toBe(5); // 0x811c9dc5
    expect(avatarTintIndex("a")).toBe(4); // 0xe40c292c
    expect(avatarTintIndex("m-granny-abc123")).toBe(3); // 0xc162404b
    expect(avatarTintIndex("Yt3kXq9vN2pLrW8sFbQe1A")).toBe(0); // 0x5197f310
  });

  it("always lands in the palette", () => {
    for (let i = 0; i < 500; i++) {
      const n = avatarTintIndex(`member-${i}-${"🐋".repeat(i % 3)}`);
      expect(n).toBeGreaterThanOrEqual(0);
      expect(n).toBeLessThan(8);
    }
    expect(AVATAR_TINTS).toHaveLength(8);
    expect(avatarTint("")).toBe("#5a9bb0");
  });
});

describe("avatarUrl", () => {
  afterEach(() => resetAvatarCache());

  it("fetches a picture once and reuses its URL", async () => {
    const avatarImage = vi.fn(async () => MOON_PNG().slice().buffer as ArrayBuffer);
    const be = { avatarImage } as unknown as Backend;
    const a = await avatarUrl(be, "aa".repeat(16));
    const b = await avatarUrl(be, "aa".repeat(16));
    expect(a).toMatch(/^blob:/);
    expect(b).toBe(a);
    expect(avatarImage).toHaveBeenCalledTimes(1);
  });

  it("shows the default for a while after a failure, then asks again", async () => {
    const avatarImage = vi.fn(async (): Promise<ArrayBuffer> => {
      throw { kind: "offline", message: "offline" };
    });
    const be = { avatarImage } as unknown as Backend;
    const id = "bb".repeat(16);
    expect(await avatarUrl(be, id, 1_000)).toBeNull();
    expect(await avatarUrl(be, id, 2_000)).toBeNull();
    expect(avatarImage).toHaveBeenCalledTimes(1);
    expect(await avatarUrl(be, id, 120_000)).toBeNull();
    expect(avatarImage).toHaveBeenCalledTimes(2);
  });

  it("refuses bytes that aren't a picture", async () => {
    const be = { avatarImage: async () => new TextEncoder().encode("<svg/>").buffer as ArrayBuffer } as unknown as Backend;
    expect(await avatarUrl(be, "cc".repeat(16))).toBeNull();
  });
});
