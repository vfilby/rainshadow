import { describe, expect, it } from "vitest";
import { bufferKey, MOCK_PASSCODE, MockBackend, parseMock } from "./index";
import type { EventDto } from "./bindings";

describe("MockBackend avatars", () => {
  it("seeds two pictures and sets, shows and clears mine on every network", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const [jpod, lpod] = await be.networks();
    const names = await be.names({ kind: "network", network: jpod!.id });
    const granny = names.find((m) => m.nick === "granny")!;
    expect(granny.avatar).toMatch(/^[0-9a-f]{32}$/);
    expect(new Uint8Array(await be.avatarImage(granny.avatar!)).slice(0, 4)).toEqual(Uint8Array.from([0x89, 0x50, 0x4e, 0x47]));
    expect(names.find((m) => m.nick === "ruffles")!.avatar).toBeNull();
    expect(await be.myAvatar()).toBeNull();

    const seen: EventDto[] = [];
    await be.onEvent((e) => seen.push(e));
    await be.setAvatar(new Uint8Array(await be.avatarImage(granny.avatar!)));
    const mine = await be.myAvatar();
    expect(mine).toMatch(/^[0-9a-f]{32}$/);
    for (const n of [jpod!, lpod!]) {
      expect((await be.names({ kind: "network", network: n.id })).find((m) => m.is_me)!.avatar).toBe(mine);
      expect(seen.some((e) => e.type === "members_changed" && e.buffer.kind === "network" && e.buffer.network === n.id)).toBe(true);
    }
    await expect(be.setAvatar(new TextEncoder().encode("not a picture"))).rejects.toMatchObject({ kind: "invalid" });
    await be.clearAvatar();
    expect(await be.myAvatar()).toBeNull();
  });

  it("parses /avatar like rainshadow-commands", () => {
    expect(parseMock("/avatar ~/me.png")).toEqual({ kind: "avatar", args: "~/me.png" });
    expect(parseMock("/avatar clear")).toEqual({ kind: "avatar", args: null });
    expect(() => parseMock("/avatar")).toThrow();
  });
});

describe("MockBackend", () => {
  it("seeds the canned world", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const titles = (await be.buffers()).map((b) => b.title);
    expect(titles).toEqual(expect.arrayContaining(["status", "jpod", "#general", "#offshore~n7edv4", "blackberry", "#watch"]));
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

describe("MockBackend channel management", () => {
  it("lists invite-only, group and can_manage like core", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const [jpod, nw] = await be.networks();
    const cs = await be.listChannels(jpod!.id);
    const pick = (n: string) => cs.find((c) => c.name === n)!;
    expect(pick("#general")).toMatchObject({ can_manage: true, invite_only: false, group: null });
    expect(pick("#council")).toMatchObject({ can_manage: false, invite_only: true, group: "Projects", joined: false });
    expect(pick("#offshore").can_manage).toBe(false); // closed
    expect((await be.listChannels(nw!.id))[0]!.can_manage).toBe(false); // not op, not creator
    await expect(be.joinChannel(jpod!.id, "#council")).rejects.toMatchObject({ kind: "not_permitted" });
  });

  it("rename keeps the buffer and its history (a channel is its group), then says so in it", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const general = (await be.buffers()).find((b) => b.title === "#general")!.id;
    const n = (await be.history(general, 500)).length;
    const seen: EventDto[] = [];
    await be.onEvent((e) => seen.push(e));
    const to = await be.renameChannel(general, "#Lobby");
    expect(to).toEqual(general);
    expect(seen[0]).toMatchObject({ type: "buffer_renamed", from: general, to: { id: general, title: "#lobby" } });
    expect(seen.map((e) => e.type)).toContain("directory_changed");
    const h = await be.history(general, 500);
    expect(h.length).toBe(n + 1);
    expect(h.at(-1)!.text).toContain("renamed #general to #lobby");
    const net = (await be.networks()).find((x) => x.name === "jpod")!.id;
    expect(await be.resolveChannel(net, "#lobby")).toEqual(general);
  });
});

describe("MockBackend v3 networks", () => {
  it("creates networks only with an unused creation link; servers come with links", async () => {
    const be = new MockBackend({ botDelayMs: 0, empty: true });
    expect(await be.servers()).toEqual([]);
    const link = "rainshadow://chat.example:8443/create?v=3&tls=1&t=Tk_9-a";
    await expect(be.createNetwork("https://chat.example", "pod", "alice")).rejects.toMatchObject({ kind: "protocol" });
    await expect(be.createNetwork(link.replace("v=3", "v=2"), "pod", "alice")).rejects.toMatchObject({ kind: "protocol" });
    const id = await be.createNetwork(link, "pod", "alice");
    expect((await be.networks())[0]).toMatchObject({ id, server_url: "https://chat.example:8443", i_am_op: true });
    expect((await be.servers()).map((s) => s.url)).toEqual(["https://chat.example:8443"]);
    await expect(be.createNetwork(link, "again", "alice")).rejects.toMatchObject({
      kind: "transport",
      message: expect.stringMatching(/refused the creation ticket/),
    });
  });

  it("makes v3 invite links without a token", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const net = (await be.networks())[0]!.id;
    const link = await be.createInvite(net);
    expect(link).toMatch(/^rainshadow:\/\/127\.0\.0\.1:7878\/join\?v=3&tls=0&s=[A-Za-z0-9_-]{43}&fp=[A-Za-z0-9_-]{22}$/);
    expect(link).not.toContain("tok=");
    await expect(be.joinNetwork("rainshadow://h/create?v=3&tls=0&t=abc", "bob")).rejects.toMatchObject({ kind: "protocol" });
  });

  it("network kick drops their query; dev info has stable IDs and no secrets", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const net = (await be.networks()).find((n) => n.name === "jpod")!.id;
    const a = await be.devInfo(net);
    expect(a).toMatchObject({ network_id: net, generation: 0, key_registered: true });
    expect(a.write_key_id).toMatch(/^[0-9a-f]{16}$/);
    expect(await be.devInfo(net)).toEqual(a);
    const general = a.groups.find((g) => g.title === "#general")!;
    expect(general).toMatchObject({ kind: "channel", members: 5 });
    expect(general.join_slot).not.toBeNull();
    expect(a.groups.find((g) => g.title === "#offshore~n7edv4")).toMatchObject({ kind: "secret channel", group_id: "00".repeat(16), join_slot: null });
    // No secrets or tokens (the kind name "secret channel" is not one).
    expect(JSON.stringify(a).replaceAll('"kind":"secret channel"', "")).not.toMatch(/secret|tok=/i);
    expect(await be.devCheckKey(net)).toEqual({ valid: true, expires_in: null });
    const seen: EventDto[] = [];
    await be.onEvent((e) => seen.push(e));
    await be.kickFromNetwork(net, "blackberry", null);
    expect(seen.some((e) => e.type === "buffer_closed" && e.buffer.kind === "query")).toBe(true);
    const b = await be.devInfo(net);
    expect(b.generation).toBe(1);
    expect(b.prev_welcome_inbox).toMatchObject({ inner: a.welcome_inbox!.inner, stored: a.welcome_inbox!.stored });
    expect(b.groups.some((g) => g.title === "blackberry")).toBe(false);
    be.setReachable(false);
    await expect(be.devCheckKey(net)).rejects.toMatchObject({ kind: "offline" });
  });

  it("dev info lists one member row per device, like the core", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const net = (await be.networks()).find((n) => n.name === "jpod")!.id;
    expect((await be.devInfo(net)).members.filter((m) => m.me)).toHaveLength(1);
    be.useDeviceLink("amber-heron");
    const mine = (await be.devInfo(net)).members.filter((m) => m.me);
    expect(mine).toHaveLength(2);
    expect(mine[0]!.member).toBe(mine[1]!.member);
    expect(mine[0]!.fingerprint).not.toBe(mine[1]!.fingerprint);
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

  it("a new data dir waits for setup: encrypt it, or skip", async () => {
    const be = new MockBackend({ botDelayMs: 0, needsSetup: true });
    expect(await be.appInfo()).toMatchObject({ needs_setup: true, locked: false, min_passcode_len: 8, touch_id_available: false });
    await expect(be.buffers()).rejects.toMatchObject({ kind: "setup" });
    await expect(be.setupEncryption("short")).rejects.toMatchObject({ kind: "invalid" });
    expect((await be.setupEncryption("long enough")).needs_setup).toBe(false);
    expect((await be.encryptionStatus()).encrypted).toBe(true);
    await expect(be.skipEncryption()).rejects.toMatchObject({ kind: "invalid" });

    const plain = new MockBackend({ botDelayMs: 0, needsSetup: true });
    expect((await plain.skipEncryption()).needs_setup).toBe(false);
    expect((await plain.encryptionStatus()).encrypted).toBe(false);
    expect((await plain.buffers()).length).toBeGreaterThan(0);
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
    // A channel is its group, never its name.
    expect(bufferKey({ kind: "channel", network: "ab", id: "cd".repeat(16) })).toBe(`chan:ab:${"cd".repeat(16)}`);
  });

  it("parseMock mirrors the common rainshadow-commands forms", () => {
    expect(parseMock("hello")).toEqual({ kind: "say", args: "hello" });
    expect(parseMock("/join songs +i")).toEqual({ kind: "join", args: { channel: "#songs", closed: true } });
    expect(parseMock("/join songs closed")).toEqual({ kind: "join", args: { channel: "#songs", closed: true } });
    expect(parseMock("/join songs +s")).toEqual({ kind: "join", args: { channel: "#songs", closed: true } });
    expect(parseMock("/join songs secret")).toEqual({ kind: "join", args: { channel: "#songs", closed: true } });
    expect(parseMock("/network join bob")).toEqual({ kind: "network_join", args: { link: null, nick: "bob" } });
    expect(() => parseMock("/nick")).toThrow();
  });
});

describe("MockBackend files", () => {
  const PNG = Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]);

  it("shares a file, previews only real images, saves without overwriting", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const general = (await be.buffers()).find((b) => b.title === "#general")!.id;
    const img = await be.sendFile(general, "../orca.png", PNG, "look", null);
    const doc = await be.sendFile(general, "notes.png", new TextEncoder().encode("not a png"), "", null);
    const h = await be.history(general, 100);
    const line = h.find((l) => l.id === img)!;
    expect(line.text).toBe("look");
    expect(line.file).toMatchObject({ name: "_orca.png", mime: "image/png", size: PNG.length, cached: true, previewable: true });
    expect(new Uint8Array(await be.filePreview(general, img))).toEqual(PNG);
    // Claims to be a PNG, isn't: no inline preview.
    await expect(be.filePreview(general, doc)).rejects.toMatchObject({ kind: "not_image" });
    const p1 = await be.saveFile(general, img);
    const p2 = await be.saveFile(general, img);
    expect(p1).toBe("/Users/mock/Downloads/_orca.png");
    expect(p2).toBe("/Users/mock/Downloads/_orca (1).png");
    await be.revealFile(p2);
    await expect(be.revealFile("/etc/passwd")).rejects.toMatchObject({ kind: "invalid" });
  });

  it("plays only real audio, previews only real PDFs, opens only what it saved", async () => {
    const be = new MockBackend({ botDelayMs: 0 });
    const shallows = (await be.buffers()).find((b) => b.title === "#shallows")!.id;
    const h = await be.history(shallows, 100);
    const pdf = h.find((l) => l.file?.media === "pdf")!;
    const wav = h.find((l) => l.file?.media === "audio")!;
    expect(pdf.file).toMatchObject({ name: "kelp-survey.pdf", openable: true });
    expect(new TextDecoder().decode(new Uint8Array(await be.filePdf(shallows, pdf.id!)).slice(0, 5))).toBe("%PDF-");
    expect(new Uint8Array(await be.fileMedia(shallows, wav.id!)).slice(8, 12)).toEqual(new TextEncoder().encode("WAVE"));
    await expect(be.fileMedia(shallows, pdf.id!)).rejects.toMatchObject({ kind: "not_media" });
    await expect(be.filePdf(shallows, wav.id!)).rejects.toMatchObject({ kind: "not_pdf" });
    expect(be.fetches[wav.id!]).toBe(2);
    await expect(be.openFile("/Users/mock/Downloads/kelp-survey.pdf")).rejects.toMatchObject({ kind: "invalid" });
    const p = await be.saveFile(shallows, pdf.id!);
    await be.openFile(p);
    expect(be.opened).toEqual([p]);
    // an app is saved but never opened
    const app = await be.sendFile(shallows, "Installer.app", new Uint8Array(4), "", null);
    expect((await be.history(shallows, 100)).find((l) => l.id === app)!.file!.openable).toBe(false);
    await expect(be.openFile(await be.saveFile(shallows, app))).rejects.toMatchObject({ kind: "not_permitted" });
  });

  it("needs the server and a channel or query", async () => {
    const be = new MockBackend({ botDelayMs: 0, offline: true });
    const bufs = await be.buffers();
    const general = bufs.find((b) => b.title === "#general")!.id;
    await expect(be.sendFile(general, "a.txt", new Uint8Array(3), "", null)).rejects.toMatchObject({ kind: "offline" });
    await expect(be.sendFile({ kind: "status" }, "a.txt", new Uint8Array(3), "", null)).rejects.toMatchObject({ kind: "invalid" });
  });
});

describe("files helpers", () => {
  it("sniffs images by bytes and names pastes", async () => {
    const { sniffImage, pastedName, mimeFor } = await import("../files");
    expect(sniffImage(Uint8Array.from([0xff, 0xd8, 0xff, 0]))).toBe("image/jpeg");
    expect(sniffImage(new TextEncoder().encode("<svg xmlns="))).toBeNull();
    expect(mimeFor("A.JPEG")).toBe("image/jpeg");
    expect(pastedName("image/png", new Date(2026, 0, 1, 9, 5, 7))).toBe("Pasted image 09.05.07.png");
  });
});
