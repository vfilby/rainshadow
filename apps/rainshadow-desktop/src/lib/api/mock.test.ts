import { describe, expect, it } from "vitest";
import { bufferKey, MOCK_PASSCODE, MockBackend, parseMock } from "./index";
import type { EventDto } from "./bindings";

describe("MockBackend", () => {
  it("seeds the canned world", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const titles = (await be.buffers()).map((b) => b.title);
    expect(titles).toEqual(expect.arrayContaining(["status", "corvidae", "#general", "#nest", "muninn", "#watch"]));
  });

  it("echoes my message and a bot threads a reply to a question", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const general = (await be.buffers()).find((b) => b.title === "#general")!.id;
    const seen: EventDto[] = [];
    await be.onEvent((e) => seen.push(e));
    const id = await be.send(general, "anyone up?", null);
    await new Promise((r) => setTimeout(r, 5));
    const lines = seen.filter((e) => e.type === "line").map((e) => (e.type === "line" ? e.line : null)!);
    expect(lines[0]!.id).toBe(id);
    expect(lines[0]!.mine).toBe(true);
    expect(lines[1]!.reply_to).toBe(id);
    expect(seen.some((e) => e.type === "line_updated")).toBe(true);
  });

  it("refuses editing someone else's message", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const general = (await be.buffers()).find((b) => b.title === "#general")!.id;
    const theirs = (await be.history(general, 50)).find((l) => l.id && !l.mine)!;
    await expect(be.edit(general, theirs.id!, "x")).rejects.toMatchObject({ kind: "not_permitted" });
  });
});

describe("MockBackend encryption at rest", () => {
  it("is locked until the right passcode; core calls fail meanwhile", async () => {
    const be = new MockBackend({ botDelayMs: 0, encrypted: true });
    expect(await be.appInfo()).toMatchObject({ locked: true, touch_id_unlock: false, startup_error: null });
    await expect(be.buffers()).rejects.toMatchObject({ kind: "encrypted" });
    await expect(be.unlock("nope")).rejects.toMatchObject({ kind: "wrong_passcode" });
    expect((await be.unlock(MOCK_PASSCODE)).locked).toBe(false);
    expect((await be.buffers()).length).toBeGreaterThan(0);
  });

  it("enable, change, Touch ID and disable follow the core's rules", async () => {
    const be = new MockBackend({ botDelayMs: 0, touchId: true });
    expect((await be.encryptionStatus()).encrypted).toBe(false);
    await expect(be.enableEncryption("short")).rejects.toMatchObject({ kind: "invalid" });
    expect((await be.enableEncryption("long enough")).encrypted).toBe(true);
    await expect(be.changePasscode("wrong", "another one")).rejects.toMatchObject({ kind: "wrong_passcode" });
    await be.changePasscode("long enough", "another one");
    expect((await be.setTouchId(true)).touch_id).toBe(true);
    const off = await be.disableEncryption("another one");
    expect(off).toMatchObject({ encrypted: false, touch_id: false });
  });
});

describe("helpers", () => {
  it("bufferKey is stable per kind", () => {
    expect(bufferKey({ kind: "status" })).toBe("status");
    expect(bufferKey({ kind: "channel", network: "ab", name: "#x" })).toBe("chan:ab:#x");
  });

  it("parseMock mirrors the common rainshadow-commands forms", () => {
    expect(parseMock("hello")).toEqual({ kind: "say", args: "hello" });
    expect(parseMock("/join lore +i")).toEqual({ kind: "join", args: { channel: "#lore", closed: true } });
    expect(parseMock("/join lore closed")).toEqual({ kind: "join", args: { channel: "#lore", closed: true } });
    expect(parseMock("/network join bob")).toEqual({ kind: "network_join", args: { link: null, nick: "bob" } });
    expect(() => parseMock("/nick")).toThrow();
  });
});
