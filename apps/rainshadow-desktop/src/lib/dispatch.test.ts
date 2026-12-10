// Composer dispatch (mirror of the TUI's App::submit) against MockBackend.
import { describe, expect, it } from "vitest";
import { bufferKey, MockBackend, shortId, type BufferRef } from "./api";
import { submit } from "./dispatch";
import { AppState } from "./state/app.svelte";

const tick = (ms = 5) => new Promise((r) => setTimeout(r, ms));

async function boot() {
  const be = new MockBackend({ botDelayMs: 0, joinDelayMs: 0 });
  const app = new AppState(be);
  await app.init();
  const here = () => ({ buffer: app.current!.dto.id as BufferRef, threadRoot: null });
  return { be, app, here };
}

describe("dispatch", () => {
  it("sends plain text and /me to the current buffer", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "caw caw", here())).toBeNull();
    expect(await submit(app, "/me ruffles feathers", here())).toBeNull();
    await tick();
    const mine = app.current!.lines.filter((l) => l.mine);
    expect(mine.map((l) => [l.kind, l.text])).toEqual(
      expect.arrayContaining([
        ["privmsg", "caw caw"],
        ["action", "ruffles feathers"],
      ]),
    );
  });

  it("thread composer sends replies to the root", async () => {
    const { app } = await boot();
    const root = app.current!.lines.find((l) => l.reply_count > 0)!;
    await submit(app, "from the thread", { buffer: app.current!.dto.id, threadRoot: root.id });
    await tick();
    const sent = app.current!.lines.find((l) => l.text === "from the thread")!;
    expect(sent.reply_to).toBe(root.id);
  });

  it("returns usage errors inline", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "/nick", here())).toMatch(/^usage: \/nick/);
    expect(await submit(app, "/frobnicate", here())).toMatch(/unknown command/);
    expect(await submit(app, "   ", here())).toBeNull();
  });

  it("/join joins an existing channel, or creates it", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "/join lore", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#lore");
    expect(await submit(app, "/join #fresh", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#fresh");
    expect(await submit(app, "/join #secret closed", here())).toBeNull();
    await tick();
    expect(app.current!.dto.closed).toBe(true);
  });

  it("names channels by group: closed ones by tag, ambiguity is an error", async () => {
    const { be, app, here } = await boot();
    const net = app.networks[0]!.id;
    // A second closed #nest (someone else's) next to mine (#nest~n7edv4).
    be.inviteMe(net, "#nest", true);
    await tick();
    const nests = app.bufs.filter((b) => b.dto.title.startsWith("#nest~"));
    expect(nests).toHaveLength(2);
    expect(await submit(app, "/msg #nest hi", here())).toMatch(/#nest could be any of .*#nest~n7edv4/);
    expect(await submit(app, "/msg #nest~n7edv4 hi there", here())).toBeNull();
    await tick();
    const mine = app.bufs.find((b) => b.dto.title === "#nest~n7edv4")!;
    expect((await be.history(mine.dto.id, 50)).some((l) => l.text === "hi there")).toBe(true);
    expect(await submit(app, "/msg #nest~n7e hi", here())).toMatch(/at least 6/);
    // A bare /join is the open #nest, created next to the closed ones.
    expect(await submit(app, "/join #nest", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#nest");
    expect(app.current!.dto.closed).toBe(false);
    // ...and now the bare name means it.
    expect(await be.resolveChannel(net, "#nest")).toEqual(app.current!.dto.id);
    // /join with a tag switches to that closed channel.
    expect(await submit(app, "/join #nest~n7edv4", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#nest~n7edv4");
  });

  it("/reply, /edit and /react resolve msgid prefixes", async () => {
    const { app, here } = await boot();
    const theirs = app.current!.lines.find((l) => l.nick === "corvus" && !l.reply_to)!;
    expect(await submit(app, `/reply ${shortId(theirs.id!)} agreed`, here())).toBeNull();
    await tick();
    const reply = app.current!.lines.find((l) => l.text === "agreed")!;
    expect(reply.reply_to).toBe(theirs.id);
    expect(await submit(app, `/edit ${shortId(reply.id!)} agreed!`, here())).toBeNull();
    expect(app.current!.lines.find((l) => l.id === reply.id)!.text).toBe("agreed!");
    expect(await submit(app, `/edit ${shortId(theirs.id!)} nope`, here())).toMatch(/only edit your own/);
    expect(await submit(app, `/react ${shortId(theirs.id!)} 👀`, here())).toBeNull();
    expect(app.current!.lines.find((l) => l.id === theirs.id)!.reactions).toEqual([{ emoji: "👀", nicks: ["huginn"] }]);
    // again toggles it off
    expect(await submit(app, `/react ${shortId(theirs.id!)} 👀`, here())).toBeNull();
    expect(app.current!.lines.find((l) => l.id === theirs.id)!.reactions).toEqual([]);
  });

  it("commands with a GUI equivalent open dialogs", async () => {
    const { app, here } = await boot();
    await submit(app, "/network invite", here());
    expect(app.dialog?.kind).toBe("invite");
    await submit(app, "/list", here());
    expect(app.dialog?.kind).toBe("directory");
    await submit(app, "/whois muninn", here());
    expect(app.dialog).toMatchObject({ kind: "whois", nick: "muninn" });
    await submit(app, "/network leave", here());
    expect(app.dialog?.kind).toBe("leave_network");
    await submit(app, "/search caw", here());
    expect(app.dialog).toMatchObject({ kind: "search", value: "caw" });
    expect(await submit(app, "/whois nobody", here())).toMatch(/no such nick/);
  });

  it("/kick shows a removal notice, then the reason; /unread marks unread", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "/kick poe spamming", here())).toBeNull();
    await tick();
    expect(app.current!.lines.at(-2)).toMatchObject({ kind: "notice", text: "poe was removed from #general by huginn" });
    expect(app.current!.lines.at(-1)).toMatchObject({ kind: "action", text: "removed poe: spamming", mine: true });
    const theirs = app.current!.lines.find((l) => l.nick === "muninn" && l.kind === "privmsg")!;
    app.open({ kind: "settings" }); // stop auto mark-read while we check
    expect(await submit(app, `/unread ${shortId(theirs.id!)}`, here())).toBeNull();
    expect(app.current!.dto.unread).toBeGreaterThan(0);
  });

  it("refuses to post an invite link from the status buffer", async () => {
    const { app } = await boot();
    await app.switchTo("status");
    const err = await submit(app, "rainshadow://x/join?v=2", { buffer: { kind: "status" }, threadRoot: null });
    expect(err).toMatch(/looks like an invite link/);
  });

  it("/rename, /mode, /group and /ungroup manage the current channel", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "/mode", here())).toBeNull();
    expect(app.current!.lines.at(-1)!.text).toMatch(/#general is open/);
    expect(await submit(app, "/mode invite", here())).toBeNull();
    expect(app.current!.dto.invite_only).toBe(true);
    expect(await submit(app, "/mode", here())).toBeNull();
    expect(app.current!.lines.at(-1)!.text).toMatch(/#general is invite-only/);
    expect(await submit(app, "/group  Side projects ", here())).toBeNull();
    expect(app.current!.dto.group).toBe("Side projects");
    expect(await submit(app, "/group", here())).toBeNull();
    expect(app.current!.lines.at(-1)!.text).toBe("#general is in the group Side projects");
    expect(await submit(app, "/ungroup", here())).toBeNull();
    expect(app.current!.dto.group).toBeNull();
    expect(await submit(app, "/rename Lobby", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#lobby");
    expect(await submit(app, "/rename #roost", here())).toMatch(/already listed/);
    expect(await submit(app, "/mode +i", here())).toMatch(/^usage: \/mode/);
  });

  it("channel management is refused where core refuses it", async () => {
    const { app, here } = await boot();
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "#nest~n7edv4")!.dto.id));
    expect(await submit(app, "/rename hideout", here())).toMatch(/closed channels can't be renamed/);
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "#watch")!.dto.id));
    expect(await submit(app, "/group Night", here())).toMatch(/only #watch's creator or a network op/);
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "muninn")!.dto.id));
    expect(await submit(app, "/mode", here())).toMatch(/\/mode works in channels/);
    // invite-only channels can't be self-joined
    expect(await submit(app, "/join council", here())).toMatch(/invite-only: ask someone in it to \/invite you/);
  });

  it("/query opens and switches to a query; /buffer switches by number", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "/query corvus", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("corvus");
    expect(await submit(app, "/buffer 1", here())).toBeNull();
    expect(bufferKey(app.current!.dto.id)).toBe(bufferKey(app.order[0]!.dto.id));
  });
});
