// The shell (REDESIGN §2, §5, §8): keymap, sidebar marks, For you, Catch-up, history, offline
// timing, and the mock's C14–C21 behaviour it relies on.
import { describe, expect, it } from "vitest";
import { bufferKey, MockBackend, type ChatLineDto, type EventDto, type ForYouItemDto } from "../api";
import { AppState } from "./app.svelte";
import {
  BANNER_AFTER_MS,
  groupForYou,
  hardFailure,
  horizonText,
  KEYS,
  kindPill,
  matchKey,
  NETWORK_PALETTE,
  networkSlot,
  rosterNames,
  showBanner,
  sidebarMark,
} from "./shell";
import { CATCHUP } from "./shell.svelte";

const tick = (ms = 5) => new Promise((r) => setTimeout(r, ms));

async function boot(opts: ConstructorParameters<typeof MockBackend>[0] = {}) {
  const be = new MockBackend({ botDelayMs: 0, joinDelayMs: 0, ...opts });
  const app = new AppState(be);
  await app.init();
  await tick();
  return { be, app };
}

const key = (o: Partial<KeyboardEvent>) =>
  ({ code: "", key: "", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...o }) as KeyboardEvent;

describe("keymap", () => {
  it("matches physical keys, so layouts don't move shortcuts", () => {
    expect(matchKey(key({ code: "Digit3", key: "3", metaKey: true }), false)).toEqual({ kind: "buffer", n: 3 });
    expect(matchKey(key({ code: "Digit0", key: "0", metaKey: true }), false)).toEqual({ kind: "catch_up" });
    // ⌥A on a Swedish Mac reports key "å"
    expect(matchKey(key({ code: "KeyA", key: "å", altKey: true }), false)).toEqual({ kind: "next_for_you" });
    expect(matchKey(key({ code: "BracketLeft", key: "[", metaKey: true }), false)).toEqual({ kind: "back" });
    expect(matchKey(key({ code: "KeyL", key: "L", metaKey: true, shiftKey: true }), false)).toEqual({ kind: "who_can_read" });
    expect(matchKey(key({ code: "KeyD", key: "D", metaKey: true, shiftKey: true }), false)).toEqual({ kind: "density" });
    expect(matchKey(key({ code: "KeyF", key: "F", metaKey: true, shiftKey: true }), false)).toEqual({ kind: "search_all" });
    expect(matchKey(key({ code: "Slash", key: "/", metaKey: true }), false)).toEqual({ kind: "keys" });
    // text size: ⌘= and ⌘+ (⇧ on the same key), ⌘-, the numpad's + and -; plain = and - type
    expect(matchKey(key({ code: "Equal", key: "=", metaKey: true }), true)).toEqual({ kind: "zoom_in" });
    expect(matchKey(key({ code: "Equal", key: "+", metaKey: true, shiftKey: true }), true)).toEqual({ kind: "zoom_in" });
    expect(matchKey(key({ code: "Minus", key: "-", metaKey: true }), true)).toEqual({ kind: "zoom_out" });
    expect(matchKey(key({ code: "NumpadAdd", key: "+", metaKey: true }), false)).toEqual({ kind: "zoom_in" });
    expect(matchKey(key({ code: "NumpadSubtract", key: "-", metaKey: true }), false)).toEqual({ kind: "zoom_out" });
    expect(matchKey(key({ code: "Equal", key: "=" }), true)).toBeNull();
    expect(matchKey(key({ code: "Minus", key: "-", altKey: true, metaKey: true }), false)).toBeNull();
    expect(matchKey(key({ code: "F6", key: "F6", shiftKey: true }), false)).toEqual({ kind: "regions", back: true });
    expect(matchKey(key({ code: "Tab", key: "Tab", altKey: true }), true)).toEqual({ kind: "previous_buffer" });
  });

  it("⌥+letter types while the composer has text; ⌥↑/⌥↓ are not the shell's", () => {
    expect(matchKey(key({ code: "KeyA", key: "å", altKey: true }), true)).toBeNull();
    expect(matchKey(key({ code: "ArrowUp", key: "ArrowUp", altKey: true }), false)).toBeNull();
    expect(matchKey(key({ code: "ArrowDown", key: "ArrowDown", altKey: true, metaKey: true }), true)).toEqual({ kind: "arrange", up: false });
    expect(matchKey(key({ code: "KeyA", key: "a" }), false)).toBeNull();
  });

  it("every key on the sheet has a section and a Mac key", () => {
    expect(new Set(KEYS.map((k) => k.id)).size).toBe(KEYS.length);
    for (const k of KEYS) expect(k.mac.length).toBeGreaterThan(0);
  });
});

describe("sidebar rules", () => {
  const chan = { id: { kind: "channel", network: "n", id: "c" } } as const;
  it("counts only what's for you; ordinary unread is a dot; quiet is nothing", () => {
    expect(sidebarMark({ ...chan, unread: 4, for_you: 2 }, "all")).toEqual({ kind: "count", n: 2 });
    expect(sidebarMark({ ...chan, unread: 4, for_you: 0 }, "all")).toEqual({ kind: "dot" });
    expect(sidebarMark({ ...chan, unread: 4, for_you: 0 }, "for_you")).toEqual({ kind: "dot" });
    expect(sidebarMark({ ...chan, unread: 4, for_you: 2 }, "quiet")).toEqual({ kind: "none" });
    expect(sidebarMark({ id: { kind: "network", network: "n" }, unread: 3, for_you: 0 }, "all")).toEqual({ kind: "none" });
  });

  it("network colours: picks stick, the rest take distinct slots in order", () => {
    expect(networkSlot("b", { b: 9 }, ["a", "b"])).toBe(9);
    const a = networkSlot("a", {}, ["a", "b"]);
    const b = networkSlot("b", {}, ["a", "b"]);
    expect(a).not.toBe(b);
    expect(NETWORK_PALETTE.map((c) => c.slot)).not.toContain(10); // alpenglow-ish sandstone is "you"
  });

  it("title bar pill and roster", () => {
    expect(kindPill({ kind: "channel", closed: true, inviteOnly: false, members: 4 })).toBe("secret · 4 can read");
    expect(kindPill({ kind: "channel", closed: false, inviteOnly: false, members: 5 })).toBe("open · 5 can read");
    expect(kindPill({ kind: "query", closed: false, inviteOnly: false, members: 2, peer: "blackberry" })).toBe("direct · blackberry");
    const ms = ["granny", "ruffles", "scarlet", "blackberry", "a", "b", "c", "d", "e"].map((nick) => ({ nick, op: nick === "blackberry" }));
    const r = rosterNames(ms);
    expect(r.more).toBe(7);
    expect(r.shown[0]!.nick).toBe("blackberry");
    expect(rosterNames(ms.slice(0, 5)).more).toBe(0);
  });
});

describe("for you", () => {
  const line = (o: Partial<ChatLineDto>): ChatLineDto =>
    ({ id: "x", buffer: { kind: "channel", network: "n", id: "c" }, nick: "granny", ts_ms: 1, text: "", mine: false, reply_to: null, ...o }) as ChatLineDto;
  it("groups the core's lines per buffer and per followed thread, strongest reason first", () => {
    const q = { kind: "query", network: "n", peer: "m" } as const;
    const items: ForYouItemDto[] = [
      { line: line({ id: "1", ts_ms: 30 }), reason: { kind: "mention" } },
      { line: line({ id: "2", ts_ms: 20 }), reason: { kind: "reply_to_me" } },
      { line: line({ id: "3", ts_ms: 40, buffer: q }), reason: { kind: "direct" } },
      { line: line({ id: "4", ts_ms: 10, reply_to: "r" }), reason: { kind: "followed_thread", root: "r" } },
    ];
    const g = groupForYou(items, () => ({ title: "#general", network: "n", networkName: "jpod" }), () => "stale join slot");
    expect(g.map((i) => [i.reason, i.count])).toEqual([
      ["direct", 1],
      ["mention", 2],
      ["followed", 1],
    ]);
    expect(g[2]!.title).toBe("stale join slot");
    expect(g[2]!.where).toBe("#general");
    expect(g[1]!.lines.map((l) => l.id)).toEqual(["2", "1"]);
  });
});

describe("offline timing", () => {
  it("no banner for short outages; at once for failures that won't clear", () => {
    expect(showBanner({ offlineSince: 1000, now: 1000 + 30_000, lastError: null })).toBe(false);
    expect(showBanner({ offlineSince: 1000, now: 1000 + BANNER_AFTER_MS, lastError: null })).toBe(true);
    expect(showBanner({ offlineSince: 1000, now: 1001, lastError: "transport: unauthorized (the server refused this network's write key)" })).toBe(true);
    expect(hardFailure("connection refused")).toBe(true);
    expect(hardFailure("No route to host")).toBe(false);
  });

  it("the horizon says it in words", () => {
    expect(horizonText({ networks: 2, down: [], queued: 0 })).toBe("clear · 2 networks");
    expect(horizonText({ networks: 2, down: ["jpod"], queued: 1 })).toBe("rain over jpod · 1 waiting");
  });
});

describe("shell with the mock", () => {
  it("opens Catch-up on launch when something is for you, with reasons", async () => {
    const { app } = await boot({ catchUp: true });
    expect(app.currentKey).toBe(CATCHUP);
    const fy = app.shell.forYou;
    expect(fy.map((i) => [i.reason, i.title])).toEqual(
      expect.arrayContaining([
        ["direct", "blackberry"],
        ["mention", "#general"],
        ["followed", "has anyone seen a…"],
      ]),
    );
    const m = app.shell.catchUp!;
    expect(m.columns.map((c) => c.net.name)).toEqual(["jpod", "lpod"]);
    expect(m.columns[1]!.also.map((a) => a.view.dto.title)).toEqual(["#watch"]);
    expect(m.newLines).toBeGreaterThan(0);
  });

  it("starts in the first channel when told to (tests, ?fresh)", async () => {
    const { app } = await boot();
    expect(app.current?.dto.title).toBe("#general");
  });

  it("⌥A walks For you, ⌘[ ⌘] go back and forward, ⌥⇥ toggles", async () => {
    const { app } = await boot({ catchUp: true });
    await app.shell.nextForYou();
    const first = app.currentKey;
    expect(first).not.toBe(CATCHUP);
    await app.shell.goNumber(3);
    const third = app.currentKey;
    await app.shell.back();
    expect(app.currentKey).toBe(first);
    await app.shell.forward();
    expect(app.currentKey).toBe(third);
    await app.shell.previousBuffer();
    expect(app.currentKey).toBe(first);
    // history: Catch-up → first → third → first
    await app.shell.back();
    expect(app.currentKey).toBe(third);
    await app.shell.back();
    await app.shell.back();
    expect(app.currentKey).toBe(CATCHUP);
  });

  it("numbers buffers per the sidebar, without the network rows", async () => {
    const { app } = await boot();
    expect(app.shell.numbered.map((b) => b.dto.title)).toEqual(["#general", "#offshore~n7edv4", "#shallows", "blackberry", "#watch"]);
    expect(app.shell.numberOf(bufferKey(app.shell.numbered[3]!.dto.id))).toBe(4);
  });

  it("notify levels: quiet drops the count and the dot", async () => {
    const { be, app } = await boot();
    const q = app.view(bufferKey(app.shell.numbered[3]!.dto.id))!;
    expect(q.dto.for_you).toBeGreaterThan(0);
    await app.shell.setNotify(q.dto.id, "quiet");
    await tick();
    expect(sidebarMark(q.dto, app.shell.notifyOf(q))).toEqual({ kind: "none" });
    expect((await be.buffers()).find((b) => bufferKey(b.id) === bufferKey(q.dto.id))!.notify).toBe("quiet");
    expect(app.toasts.at(-1)?.command).toBe("/notify quiet");
  });

  it("compared marks (C18): mark, then a key change shows loudly", async () => {
    const { be, app } = await boot();
    const net = app.networks[0]!.id;
    const ms = await app.refreshMembers({ kind: "network", network: net });
    const granny = ms.find((m) => m.nick === "granny")!;
    expect(app.shell.comparedOf(net, granny)).toBe("no");
    await app.shell.setCompared(net, granny, true);
    let fresh = app.members[bufferKey({ kind: "network", network: net })]!.find((m) => m.nick === "granny")!;
    expect(app.shell.comparedOf(net, fresh)).toBe("yes");
    expect(app.toasts.at(-1)?.command).toBe("/verify granny");
    const seen: EventDto[] = [];
    await be.onEvent((e) => seen.push(e));
    be.changeKey(net, "granny");
    await tick();
    expect(seen.some((e) => e.type === "compared_key_changed" && e.nick === "granny")).toBe(true);
    fresh = (await be.names({ kind: "network", network: net })).find((m) => m.nick === "granny")!;
    expect(app.shell.comparedOf(net, fresh)).toBe("changed");
  });

  it("Done here marks one network read; Mark all read the rest", async () => {
    const { app } = await boot({ catchUp: true });
    const [jpod, nw] = app.networks;
    await app.shell.doneWith(jpod!.id);
    expect(app.shell.forYou.filter((i) => i.network === jpod!.id)).toEqual([]);
    expect(app.shell.catchUp!.columns.map((c) => c.net.id)).toEqual([nw!.id]);
    await app.shell.markAllRead();
    expect(app.shell.catchUp!.columns).toEqual([]);
  });

  it("offline: the banner waits two minutes; the announcer says it once", async () => {
    const { be, app } = await boot();
    be.setReachable(false);
    await tick();
    expect(app.offlineServers.length).toBe(1);
    expect(app.shell.bannerServers).toEqual([]);
    expect(app.shell.announcement).toMatch(/jpod and lpod is out of reach|out of reach/);
    app.shell.now = Date.now() + BANNER_AFTER_MS + 1000;
    expect(app.shell.bannerServers.length).toBe(1);
    be.setReachable(true);
    await tick();
    expect(app.shell.announcement).toMatch(/is back/);
    app.shell.destroy();
  });
});

describe("mark unread on screen", () => {
  it("stays unread until the reader moves on", async () => {
    const { be, app } = await boot();
    const g = app.current!;
    const line = g.lines.find((l) => !l.mine && l.kind === "privmsg" && !l.reply_to)!;
    await be.markUnread(g.dto.id, line.id!);
    await tick(200);
    expect(app.readHold).toBe(bufferKey(g.dto.id));
    expect(app.current!.dto.unread).toBeGreaterThan(0);
    // a new line while held doesn't read it either
    await tick(200);
    expect((await be.buffers()).find((b) => bufferKey(b.id) === bufferKey(g.dto.id))!.unread).toBeGreaterThan(0);
    await app.shell.goNumber(3);
    expect(app.readHold).toBeNull();
  });
});

describe("mock C14–C21", () => {
  it("read positions survive (C14) and say when you stepped away", async () => {
    const { be, app } = await boot();
    const g = app.current!;
    const before = (await be.buffers()).find((b) => bufferKey(b.id) === bufferKey(g.dto.id))!;
    expect(before.read.seq).toBeGreaterThan(0);
    expect(before.read.at_ms).toBeGreaterThan(0);
    expect(before.read.prev_seq).toBeLessThan(before.read.seq);
  });

  it("removals show as a seam in progress, then settle (C16)", async () => {
    const { be, app } = await boot();
    const g = app.current!;
    const seen: EventDto[] = [];
    await be.onEvent((e) => seen.push(e));
    await be.kick(g.dto.id, "scarlet", "off to #songs");
    const notice = seen.find((e) => e.type === "line" && e.line.change)!;
    expect(notice.type === "line" && notice.line.change).toMatchObject({ kind: "removing", nick: "scarlet", in_progress: true, reason: "off to #songs" });
    await tick(10);
    const settled = seen.find((e) => e.type === "seam_updated");
    expect(settled?.type === "seam_updated" && settled.line.change).toMatchObject({ kind: "removed", in_progress: false });
  });

  it("message path (C21) for my own line", async () => {
    const { be, app } = await boot();
    const id = await be.send(app.current!.dto.id, "hello", null);
    const p = await be.messagePath(app.current!.dto.id, id);
    expect(p.mine).toBe(true);
    expect(p.sent_ms).not.toBeNull();
    expect(p.sealed_for.how).toBe("recorded");
    expect(p.sealed_for.names).toContain("blackberry");
    expect(p.held_until_ms - p.written_ms).toBe(14 * 86400 * 1000);
  });

  it("follow (C15) and highlight words (C17)", async () => {
    const { be, app } = await boot();
    const net = app.networks[0]!.id;
    expect(await be.addHighlight(net, "orca")).toEqual(["orca"]);
    expect(await be.addHighlight(net, "Orca ")).toEqual(["orca"]);
    expect(await be.removeHighlight(net, "ORCA")).toEqual([]);
    const followed = await be.followedThreads();
    expect(followed.map((t) => [t.following, t.new_replies, t.repliers])).toEqual([[true, 1, ["ruffles", "granny", "blackberry"]]]);
    // reading the thread clears its news; For you drops it
    await be.markThreadRead(followed[0]!.buffer, followed[0]!.root);
    expect((await be.followedThreads())[0]!.new_replies).toBe(0);
    await app.shell.refresh();
    expect(app.shell.forYou.some((i) => i.reason === "followed")).toBe(false);
  });
});
