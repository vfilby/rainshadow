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
    expect(await submit(app, "click click", here())).toBeNull();
    expect(await submit(app, "/me spyhops", here())).toBeNull();
    await tick();
    const mine = app.current!.lines.filter((l) => l.mine);
    expect(mine.map((l) => [l.kind, l.text])).toEqual(
      expect.arrayContaining([
        ["privmsg", "click click"],
        ["action", "spyhops"],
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
    expect(await submit(app, "/join songs", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#songs");
    expect(await submit(app, "/join #fresh", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#fresh");
    expect(await submit(app, "/join #secret secret", here())).toBeNull();
    await tick();
    expect(app.current!.dto.closed).toBe(true);
  });

  it("names channels by group: closed ones by tag, ambiguity is an error", async () => {
    const { be, app, here } = await boot();
    const net = app.networks[0]!.id;
    // A second closed #offshore (someone else's) next to mine (#offshore~n7edv4).
    be.inviteMe(net, "#offshore", true);
    await tick();
    const offshores = app.bufs.filter((b) => b.dto.title.startsWith("#offshore~"));
    expect(offshores).toHaveLength(2);
    expect(await submit(app, "/msg #offshore hi", here())).toMatch(/#offshore could be any of .*#offshore~n7edv4/);
    expect(await submit(app, "/msg #offshore~n7edv4 hi there", here())).toBeNull();
    await tick();
    const mine = app.bufs.find((b) => b.dto.title === "#offshore~n7edv4")!;
    expect((await be.history(mine.dto.id, 50)).some((l) => l.text === "hi there")).toBe(true);
    expect(await submit(app, "/msg #offshore~n7e hi", here())).toMatch(/at least 6/);
    // A bare /join is the open #offshore, created next to the closed ones.
    expect(await submit(app, "/join #offshore", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#offshore");
    expect(app.current!.dto.closed).toBe(false);
    // ...and now the bare name means it.
    expect(await be.resolveChannel(net, "#offshore")).toEqual(app.current!.dto.id);
    // /join with a tag switches to that closed channel.
    expect(await submit(app, "/join #offshore~n7edv4", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("#offshore~n7edv4");
  });

  it("/reply, /edit and /react resolve msgid prefixes", async () => {
    const { app, here } = await boot();
    const theirs = app.current!.lines.find((l) => l.nick === "ruffles" && !l.reply_to)!;
    expect(await submit(app, `/reply ${shortId(theirs.id!)} agreed`, here())).toBeNull();
    await tick();
    const reply = app.current!.lines.find((l) => l.text === "agreed")!;
    expect(reply.reply_to).toBe(theirs.id);
    expect(await submit(app, `/edit ${shortId(reply.id!)} agreed!`, here())).toBeNull();
    expect(app.current!.lines.find((l) => l.id === reply.id)!.text).toBe("agreed!");
    expect(await submit(app, `/edit ${shortId(theirs.id!)} nope`, here())).toMatch(/only edit your own/);
    expect(await submit(app, `/react ${shortId(theirs.id!)} 👀`, here())).toBeNull();
    expect(app.current!.lines.find((l) => l.id === theirs.id)!.reactions).toEqual([{ emoji: "👀", nicks: ["tahlequah"] }]);
    // again toggles it off
    expect(await submit(app, `/react ${shortId(theirs.id!)} 👀`, here())).toBeNull();
    expect(app.current!.lines.find((l) => l.id === theirs.id)!.reactions).toEqual([]);
  });

  it("/network invite <note> hands the note to the dialog, which mints the link", async () => {
    const { be, app, here } = await boot();
    const net = app.networks[0]!.id;
    const before = (await be.invites(net)).length;
    expect(await submit(app, "/network invite jeeves the butler", here())).toBeNull();
    expect(app.dialog).toMatchObject({ kind: "invite", network: net, nick: "jeeves the butler" });
    expect(app.dialog!.value).not.toBe("list");
    // dispatch mints nothing itself: a link minted here would never be shown
    expect(await be.invites(net)).toHaveLength(before);
  });

  it("commands with a GUI equivalent open dialogs", async () => {
    const { app, here } = await boot();
    await submit(app, "/network invite", here());
    expect(app.dialog?.kind).toBe("invite");
    await submit(app, "/list", here());
    expect(app.dialog?.kind).toBe("directory");
    await submit(app, "/whois blackberry", here());
    expect(app.dialog).toMatchObject({ kind: "whois", nick: "blackberry" });
    await submit(app, "/network leave", here());
    expect(app.dialog?.kind).toBe("leave_network");
    await submit(app, "/search click", here());
    expect(app.dialog).toMatchObject({ kind: "search", value: "click" });
    expect(await submit(app, "/whois nobody", here())).toMatch(/no such nick/);
  });

  it("/hook add opens the link sheet and puts nothing in the buffer; list, link and remove follow", async () => {
    const { app, be, here } = await boot();
    expect(app.current!.dto.title).toBe("#general"); // mine: creator or op may add hooks
    expect(await submit(app, "/hook add ci", here())).toBeNull();
    expect(app.dialog).toMatchObject({ kind: "hook_link", channel: here().buffer, value: "ci", flag: true });
    expect(app.dialog!.link).toMatch(/^rainshadow:\/\/.+\/hook\?/);
    // the link is a bearer capability: never printed where scrollback would keep it
    expect(app.current!.lines.some((l) => l.text.includes("rainshadow://"))).toBe(false);
    app.close();
    expect(await submit(app, "/hook add ci", here())).toMatch(/already has a hook named ci/);
    expect(await submit(app, "/hook add blackberry", here())).toMatch(/member's nick/);
    expect(await submit(app, "/hook", here())).toBeNull();
    await tick();
    expect(app.current!.lines.at(-1)!.text).toMatch(/^~ci {2}\(added by you; key rotated 0 times\)/);
    expect(await submit(app, "/hook link ci", here())).toBeNull();
    expect(app.dialog).toMatchObject({ kind: "hook_link", value: "ci", flag: false });
    app.close();
    expect(await submit(app, "/hook link nope", here())).toMatch(/no webhook named nope/);
    expect(await submit(app, "/hook remove ci", here())).toBeNull();
    await tick();
    expect(app.current!.lines.at(-1)!.text).toMatch(/webhook ~ci removed/);
    expect(await submit(app, "/hook list", here())).toBeNull();
    await tick();
    expect(app.current!.lines.at(-1)!.text).toMatch(/no webhooks here/);
    // offline: the error shows under the composer and no sheet opens
    be.setReachable(false);
    expect(await submit(app, "/hook add later", here())).toMatch(/offline|reach/i);
    expect(app.dialog).toBeNull();
    // not in a channel: told so
    await app.switchTo("status");
    expect(await submit(app, "/hook add ci", here())).toMatch(/works in channels/);
  });

  it("/device link opens the sheet with the link, and puts nothing in the buffer", async () => {
    const { app, be, here } = await boot();
    const lines = app.current!.lines.length;
    expect(await submit(app, "/device link", here())).toBeNull();
    expect(app.dialog).toMatchObject({ kind: "device_link", network: app.networks[0]!.id });
    expect(app.dialog!.link).toMatch(/^rainshadow:\/\/.+\/device\?/);
    // the link is a secret: it isn't printed where a screenshot or a scrollback would keep it
    expect(app.current!.lines.length).toBe(lines);
    expect(app.current!.lines.some((l) => l.text.includes("rainshadow://"))).toBe(false);
    // offline: the error shows under the composer and no sheet opens
    app.close();
    be.setReachable(false);
    expect(await submit(app, "/device link", here())).toMatch(/offline|reach/i);
    expect(app.dialog).toBeNull();
  });

  it("quitting while a new device's history is still going out asks first (issue #1)", async () => {
    const { app, be, here } = await boot();
    expect(app.historyOwed).toEqual([]);
    // Nothing owed: /quit in the browser just says how to quit.
    expect(await submit(app, "/quit", here())).toBeNull();
    expect(app.dialog).toBeNull();
    // A device uses the link: one upload per network is owed by this Mac.
    be.useDeviceLink("amber-heron");
    await tick();
    expect(app.historyOwed.length).toBe(app.networks.length);
    expect(app.historyOwed.every((t) => t.device === "amber-heron" && t.state === "pending")).toBe(true);
    await submit(app, "/quit", here());
    expect(app.dialog).toMatchObject({ kind: "quit" });
    app.close();
    // Sent: quitting is plain again; the finished transfers stay listed.
    be.finishHistory();
    await tick();
    expect(app.historyOwed).toEqual([]);
    expect(app.historyTransfers.every((t) => t.state === "done")).toBe(true);
    await submit(app, "/quit", here());
    expect(app.dialog).toBeNull();
  });

  it("/kick shows a removal notice, then the reason; /unread marks unread", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "/kick granny spamming", here())).toBeNull();
    await tick();
    expect(app.current!.lines.at(-2)).toMatchObject({ kind: "notice", text: "granny was removed from #general by tahlequah" });
    expect(app.current!.lines.at(-1)).toMatchObject({ kind: "action", text: "removed granny: spamming", mine: true });
    const theirs = app.current!.lines.find((l) => l.nick === "blackberry" && l.kind === "privmsg")!;
    app.open({ kind: "settings" }); // stop auto mark-read while we check
    expect(await submit(app, `/unread ${shortId(theirs.id!)}`, here())).toBeNull();
    expect(app.current!.dto.unread).toBeGreaterThan(0);
  });

  it("refuses to post an invite or creation link from the status buffer", async () => {
    const { app } = await boot();
    await app.switchTo("status");
    const err = await submit(app, "rainshadow://x/join?v=3", { buffer: { kind: "status" }, threadRoot: null });
    expect(err).toMatch(/looks like an invite link/);
    const c = await submit(app, "rainshadow://x/create?v=3&tls=0&t=abc", { buffer: { kind: "status" }, threadRoot: null });
    expect(c).toMatch(/looks like a creation link/);
  });

  it("/network create takes a creation link (single use), or opens the dialog without one", async () => {
    const { app, here } = await boot();
    const link = "rainshadow://relay.example:7878/create?v=3&tls=0&t=tk1";
    expect(await submit(app, `/network create ${link} kpod alice`, here())).toBeNull();
    await tick();
    const net = app.networks.find((n) => n.name === "kpod")!;
    expect(net).toMatchObject({ my_nick: "alice", i_am_op: true, server_url: "http://relay.example:7878" });
    expect(app.current!.dto.id).toEqual({ kind: "network", network: net.id });
    expect(app.servers.map((s) => s.url)).toContain("http://relay.example:7878");
    expect(await submit(app, `/network create ${link} again`, here())).toMatch(/refused this creation link/);
    expect(await submit(app, "/network create rainshadow://h/join?v=3&tls=0&s=x&fp=y pod", here())).toMatch(/that is an invite link/);
    expect(await submit(app, "/network create pod bob", here())).toBeNull();
    expect(app.dialog).toMatchObject({ kind: "create_network", value: "pod", nick: "bob" });
    expect(await submit(app, "/server add http://h:7878 tok", here())).toMatch(/servers aren't added by hand anymore/);
  });

  it("/network kick removes someone from the whole network and starts a generation", async () => {
    const { be, app, here } = await boot();
    const net = app.networks.find((n) => n.name === "jpod")!.id;
    const before = await be.devInfo(net);
    expect(await submit(app, "/network kick scarlet too noisy", here())).toBeNull();
    await tick();
    const after = await be.devInfo(net);
    expect(after.members.map((m) => m.nick)).not.toContain("scarlet");
    expect(after.generation).toBe(before.generation + 1);
    expect(after.write_key_id).not.toBe(before.write_key_id);
    const lines = (await be.history({ kind: "network", network: net }, 10)).map((l) => l.text);
    expect(lines).toEqual(expect.arrayContaining(["scarlet was removed from jpod by tahlequah", "too noisy"]));
    expect(await submit(app, "/network kick tahlequah", here())).toMatch(/can't kick yourself/);
    expect(await submit(app, "/network kick nobody", here())).toMatch(/no such nick/);
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "#watch")!.dto.id));
    expect(await submit(app, "/network kick sentinel", here())).toMatch(/only ops/);
  });

  it("/dev on|off sets dev mode; bare /dev opens the panel only when on", async () => {
    const { app, here } = await boot();
    expect(app.settings.dev_mode).toBe(false);
    expect(await submit(app, "/dev", here())).toMatch(/dev mode is off.*\/dev on/);
    expect(app.dialog).toBeNull();
    expect(await submit(app, "/dev on", here())).toBeNull();
    expect(app.settings.dev_mode).toBe(true);
    expect(await submit(app, "/dev", here())).toBeNull();
    expect(app.dialog).toMatchObject({ kind: "dev", network: app.networks[0]!.id });
    app.close();
    expect(await submit(app, "/dev off", here())).toBeNull();
    expect(app.settings.dev_mode).toBe(false);
    expect(await submit(app, "/dev maybe", here())).toMatch(/^usage: \/dev/);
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
    expect(await submit(app, "/rename #shallows", here())).toMatch(/already listed/);
    expect(await submit(app, "/mode +i", here())).toMatch(/^usage: \/mode/);
  });

  it("channel management is refused where core refuses it", async () => {
    const { app, here } = await boot();
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "#offshore~n7edv4")!.dto.id));
    expect(await submit(app, "/rename hideout", here())).toMatch(/secret channels can't be renamed/);
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "#watch")!.dto.id));
    expect(await submit(app, "/group Night", here())).toMatch(/only #watch's creator or a network op/);
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "blackberry")!.dto.id));
    expect(await submit(app, "/mode", here())).toMatch(/\/mode works in channels/);
    // invite-only channels can't be self-joined
    expect(await submit(app, "/join council", here())).toMatch(/invite-only: ask someone in it to \/invite you/);
  });

  it("/query opens and switches to a query; /buffer switches by number", async () => {
    const { app, here } = await boot();
    expect(await submit(app, "/query ruffles", here())).toBeNull();
    await tick();
    expect(app.current!.dto.title).toBe("ruffles");
    expect(await submit(app, "/buffer 1", here())).toBeNull();
    expect(bufferKey(app.current!.dto.id)).toBe(bufferKey(app.order[0]!.dto.id));
  });
  it("phase R commands: /notify, /follow and /unfollow, /why, /highlight, /privacy", async () => {
    const { app, here } = await boot();
    await app.switchTo(bufferKey(app.bufs.find((b) => b.dto.title === "#general")!.dto.id));
    const k = app.currentKey;
    expect(await submit(app, "/notify quiet", here())).toBeNull();
    expect(app.view(k)!.dto.notify).toBe("quiet");
    expect(await submit(app, "/notify", here())).toBeNull();
    expect(app.view(k)!.lines.at(-1)!.text).toMatch(/^notify quiet/);

    const root = app.current!.lines.find((l) => l.reply_count > 0)!;
    expect(await submit(app, `/unfollow ${shortId(root.id!)}`, here())).toBeNull();
    expect(app.isFollowing(app.current!.dto.id, root.id!)).toBe(false);
    expect(await submit(app, `/follow ${shortId(root.id!)}`, here())).toBeNull();
    expect(app.isFollowing(app.current!.dto.id, root.id!)).toBe(true);
    expect(await submit(app, "/follow", here())).toMatch(/run it in a thread/);

    expect(await submit(app, `/why ${shortId(root.id!)}`, here())).toBeNull();
    expect(app.pathRequest).toMatchObject({ key: k, id: root.id });

    expect(await submit(app, "/highlight add rota", here())).toBeNull();
    expect(app.view(k)!.lines.at(-1)!.text).toContain("rota");
    expect(await submit(app, "/privacy here", here())).toBeNull();
    expect(app.dialog).toMatchObject({ kind: "privacy", value: "mac" });
  });

  it("/save and /open with no id take the selected line's file, else the latest one here", async () => {
    const { be, app, here } = await boot();
    const trace = app.current!.lines.find((l) => l.file?.name === "join-slot-trace.log")!;
    expect(await submit(app, "/save", here())).toBeNull();
    expect(be.saved).toEqual(["/Users/mock/Downloads/join-slot-trace.log"]);
    expect(app.savedFiles[trace.id!]).toBe(be.saved[0]);
    // /open reuses the copy already saved
    expect(await submit(app, "/open", here())).toBeNull();
    expect(be.saved).toHaveLength(1);
    expect(be.opened).toEqual(["/Users/mock/Downloads/join-slot-trace.log"]);
    // a selected file line wins
    const sent = await be.sendFile(app.current!.dto.id, "later.txt", new TextEncoder().encode("x"), "", null);
    await tick();
    app.selection = { key: bufferKey(app.current!.dto.id), line: trace };
    await submit(app, "/save", here());
    expect(be.saved.at(-1)).toBe("/Users/mock/Downloads/join-slot-trace (1).log");
    app.selection = null;
    await submit(app, "/save", here());
    expect(be.saved.at(-1)).toBe("/Users/mock/Downloads/later.txt");
    expect(app.savedFiles[sent]).toBe("/Users/mock/Downloads/later.txt");
  });

  it("/save with no file in the buffer says how to name one", async () => {
    const { app } = await boot();
    const q = app.bufs.find((b) => b.dto.title === "blackberry")!.dto.id;
    expect(await submit(app, "/save", { buffer: q, threadRoot: null })).toMatch(/no file here/);
  });
});
