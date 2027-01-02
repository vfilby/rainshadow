// AppState against MockBackend: event handling, unread/mentions, paging, threads, startup.
import { describe, expect, it } from "vitest";
import { bufferKey, MockBackend } from "../api";
import { AppState, capView, groupChannels, PAGE, type BufView, type UiLine } from "./app.svelte";

const tick = (ms = 5) => new Promise((r) => setTimeout(r, ms));

async function boot(opts: ConstructorParameters<typeof MockBackend>[0] = {}) {
  const be = new MockBackend({ botDelayMs: 0, joinDelayMs: 0, ...opts });
  const app = new AppState(be);
  await app.init();
  return { be, app };
}

function key(app: AppState, title: string): string {
  const b = app.bufs.find((x) => x.dto.title === title);
  if (!b) throw new Error(`no buffer ${title}`);
  return bufferKey(b.dto.id);
}

describe("AppState", () => {
  it("starts in the first channel, with lines loaded and read", async () => {
    const { app } = await boot();
    expect(app.ready).toBe(true);
    expect(app.current?.dto.title).toBe("#general");
    expect(app.current?.loaded).toBe(true);
    expect(app.current?.lines.length).toBeGreaterThan(3);
    expect(app.current?.dto.unread).toBe(0);
    // sidebar: networks in order, ungrouped channels A–Z, then each group, then queries
    expect(app.order.map((b) => b.dto.title)).toEqual(["jpod", "#general", "#offshore~n7edv4", "#shallows", "blackberry", "lpod", "#watch"]);
  });

  it("appends live lines to the current buffer and counts unread elsewhere", async () => {
    const { be, app } = await boot();
    const general = app.current!;
    const q = app.view(key(app, "blackberry"))!;
    const before = general.lines.length;
    await be.send(general.dto.id, "hello pod", null);
    await tick();
    expect(general.lines.length).toBeGreaterThanOrEqual(before + 2); // mine + bot reply
    expect(general.lines.at(-2)!.text).toBe("hello pod");
    expect(general.dto.unread).toBe(0);
    // a line in another buffer: unread + mention (every query line counts)
    await be.send(q.dto.id, "you there?", null);
    await tick();
    expect(q.dto.unread).toBeGreaterThan(0);
    expect(app.mentionsOf(q)).toBeGreaterThan(0);
  });

  it("shows a bot at work until it answers, unless the setting is off", async () => {
    const { be, app } = await boot({ botDelayMs: 30 });
    const general = app.current!.dto.id;
    await be.send(general, "anyone?", null);
    await tick();
    const root = [...app.current!.lines].reverse().find((l) => l.text === "anyone?")!.id!;
    // its message is shown: under it; not shown: at the bottom, marked; and in its thread
    const shown = app.activityIn(general, [{ id: root, root }]);
    expect(shown.inline.get(root)).toMatch(/: looking it up…$/);
    expect(shown.bottom).toEqual([]);
    const missing = app.activityIn(general, []);
    expect(missing.inline.size).toBe(0);
    expect(missing.bottom).toHaveLength(1);
    expect(missing.bottom[0]!.text).toMatch(/: looking it up… \(in a thread\)$/);
    expect(missing.bottom[0]!.thread).toBe(root);
    expect(app.activityInThread(general, root)[0]).toMatch(/: looking it up…$/);
    // Settings › Show bot activity off: nowhere.
    await app.updateSettings({ show_bot_activity: false });
    expect(app.activityIn(general, [{ id: root, root }])).toEqual({ inline: new Map(), bottom: [] });
    expect(app.activityIn(general, [])).toEqual({ inline: new Map(), bottom: [] });
    expect(app.activityInThread(general, root)).toEqual([]);
    await app.updateSettings({ show_bot_activity: true });
    await tick(60);
    expect(app.activityInThread(general, root), "the answer cleared it").toEqual([]);
    expect(app.activityIn(general, [{ id: root, root }]).inline.size).toBe(0);
    // A closed buffer takes its lines with it.
    app.onEvent({ type: "activity", activity: { buffer: general, member: "m-x", nick: "x", text: "", thread: null, expires_ms: 1 } });
    expect(app.activityIn(general, []).bottom).toEqual([{ text: "x is thinking…", thread: null }]);
    app.onEvent({ type: "buffer_closed", buffer: general });
    expect(app.activityIn(general, []).bottom).toEqual([]);
  });

  it("switching marks read and sets the new-messages divider", async () => {
    const { app } = await boot();
    const k = key(app, "blackberry");
    expect(app.view(k)!.dto.unread).toBeGreaterThan(0);
    await app.switchTo(k);
    expect(app.view(k)!.dto.unread).toBe(0);
    expect(app.view(k)!.dividerKey).not.toBeNull();
  });

  it("pages older history with historyBefore until the start", async () => {
    const { app } = await boot();
    const k = key(app, "#watch");
    await app.switchTo(k);
    const v = app.view(k)!;
    expect(v.lines.length).toBe(200);
    expect(v.hasOlder).toBe(true);
    const added = await app.loadOlder(v);
    expect(added).toBe(61);
    expect(v.hasOlder).toBe(false);
    expect(v.lines[0]!.text).toBe("watch log 1: nothing stirs");
    const seqs = v.lines.map((l) => l.seq);
    expect(seqs).toEqual([...seqs].sort((a, b) => a - b));
    expect(new Set(seqs).size).toBe(seqs.length);
  });

  it("opens a thread and receives replies live", async () => {
    const { be, app } = await boot();
    const general = app.current!;
    const root = general.lines.find((l) => l.reply_count > 0)!;
    await app.openThread(general.dto.id, root.id!);
    expect(app.thread?.lines.length).toBe(5); // root, ruffles, granny, granny's file, blackberry (the followed thread's news)
    await be.send(general.dto.id, "late reply", root.id);
    await tick();
    expect(app.thread?.lines.map((l) => l.text)).toContain("late reply");
    // the root's reply count updated via line_updated
    expect(general.lines.find((l) => l.id === root.id)!.reply_count).toBe(5);
  });

  it("applies reactions and edits from line_updated", async () => {
    const { be, app } = await boot();
    const general = app.current!;
    const id = await be.send(general.dto.id, "typo", null);
    await be.edit(general.dto.id, id, "fixed");
    await be.react(general.dto.id, id, "🌊", false);
    const l = general.lines.find((x) => x.id === id)!;
    expect(l.text).toBe("fixed");
    expect(l.edited).toBe(true);
    expect(l.reactions).toEqual([{ emoji: "🌊", nicks: ["tahlequah"] }]);
  });

  it("removes a network's buffers when leaving it", async () => {
    const { be, app } = await boot();
    const nw = app.networks.find((n) => n.name === "lpod")!;
    await app.switchTo(key(app, "#watch"));
    await be.leaveNetwork(nw.id);
    await tick();
    expect(app.networks.map((n) => n.name)).toEqual(["jpod"]);
    expect(app.bufs.some((b) => b.dto.title === "#watch")).toBe(false);
    expect(app.current?.dto.title).not.toBe("#watch");
  });

  it("shows the startup error and recovers on retry", async () => {
    const { app } = await boot({ locked: true });
    expect(app.ready).toBe(false);
    expect(app.startupError).toMatch(/already open in another rainshadow client/);
    await app.retry();
    expect(app.startupError).toBeNull();
    expect(app.ready).toBe(true);
  });

  it("a new data dir shows setup first; a passcode encrypts it and starts (Touch ID after)", async () => {
    const { be, app } = await boot({ needsSetup: true, empty: true, touchId: true });
    expect(app.needsSetup).toBe(true);
    expect(app.ready).toBe(false);
    expect(app.touchIdAvailable).toBe(true);
    expect(await app.setUp("short")).toMatch(/at least 8/);
    expect(app.needsSetup).toBe(true);
    expect(await app.setUp("long enough", true)).toBeNull();
    expect(app.needsSetup).toBe(false);
    expect(app.ready).toBe(true);
    expect(app.firstRun).toBe(true);
    expect(await be.encryptionStatus()).toMatchObject({ encrypted: true, touch_id: true });
  });

  it("continuing without encryption starts in plaintext", async () => {
    const { be, app } = await boot({ needsSetup: true });
    expect(await app.setUp(null)).toBeNull();
    expect(app.needsSetup).toBe(false);
    expect(app.ready).toBe(true);
    expect((await be.encryptionStatus()).encrypted).toBe(false);
  });

  it("stores settings through the backend (clamped)", async () => {
    const { app } = await boot();
    await app.updateSettings({ poll_ms: 10, theme: "dark" });
    expect(app.settings.poll_ms).toBe(250);
    expect(app.settings.theme).toBe("dark");
    await app.updateSettings({ density: "log" });
    await tick();
    expect(app.settings.density).toBe("log");
  });

  it("tells the backend what's on screen (null under a dialog)", async () => {
    const { be, app } = await boot();
    await tick();
    expect(be.viewing).toEqual(app.current!.dto.id);
    app.open({ kind: "settings" });
    await tick();
    expect(be.viewing).toBeNull();
    app.close();
    await tick();
    expect(be.viewing).toEqual(app.current!.dto.id);
  });

  it("switches to a joined network after /network join", async () => {
    const { be, app } = await boot();
    await be.joinNetwork("rainshadow://127.0.0.1:7878/join?v=3&tls=0&s=cd&fp=AAAAAAAAAAAAAAAAAAAAAA", "bob");
    app.awaitingJoin = true;
    await app.refreshPending();
    expect(app.pending.length).toBe(1);
    await tick(20);
    expect(app.current?.dto.title).toMatch(/^pod-/);
    expect(app.pending.length).toBe(0);
  });

  it("closes the sheet that was waiting when the join lands, ⌘N as well as ⌘J", async () => {
    for (const kind of ["join_network", "create_network"] as const) {
      const { be, app } = await boot();
      app.open({ kind });
      await be.joinNetwork("rainshadow://127.0.0.1:7878/join?v=3&tls=0&s=cd&fp=AAAAAAAAAAAAAAAAAAAAAA", "bob");
      app.awaitingJoin = true;
      await tick(20);
      expect(app.dialog, kind).toBeNull();
      expect(app.current?.dto.title).toMatch(/^pod-/);
    }
  });
});

describe("channel management", () => {
  it("groups channels in my layout's order: the core's sort, cut at each section", () => {
    const v = (title: string, section: string | null, sort: number) => ({ dto: { title, section, sort } }) as unknown as BufView;
    const gs = groupChannels("n", [v("#zed", "beta", 4), v("#b", null, 0), v("#a", "Alpha", 2), v("#y", "beta", 3), v("#c", null, 1)]);
    expect(gs.map((g) => [g.name, g.key, g.channels.map((b) => b.dto.title)])).toEqual([
      [null, null, ["#b", "#c"]],
      ["Alpha", "n/Alpha", ["#a"]],
      ["beta", "n/beta", ["#y", "#zed"]],
    ]);
  });

  it("arranges my own sections and networks (SPEC §8.10): moves, steps, renames, reset", async () => {
    const { be, app } = await boot();
    const net = app.sidebar[0]!.net.id;
    const titles = () => app.sidebar[0]!.groups.map((g) => [g.name, g.channels.map((b) => b.dto.title)]);
    const chan = (t: string) => app.sidebar[0]!.channels.find((b) => b.dto.title === t)!.dto.id;
    const before = titles();
    expect(before[0]![0]).toBeNull();

    await be.moveChannel(chan("#general"), "Favourites", null);
    await tick();
    expect(titles().find((g) => g[0] === "Favourites")).toEqual(["Favourites", ["#general"]]);
    await be.moveChannel(chan("#shallows"), "favourites", chan("#general"));
    await tick();
    expect(titles().find((g) => g[0] === "Favourites")).toEqual(["Favourites", ["#shallows", "#general"]]);
    await be.moveSection(net, "Favourites", null);
    await tick();
    expect(titles().at(-1)![0]).toBe("Favourites");
    await be.stepChannel(chan("#general"), true);
    await tick();
    expect(titles().find((g) => g[0] === "Favourites")).toEqual(["Favourites", ["#general", "#shallows"]]);
    await be.renameSection(net, "Favourites", "Top");
    await tick();
    expect(titles().find((g) => g[0] === "Top")).toEqual(["Top", ["#general", "#shallows"]]);

    await be.resetLayout(net);
    await tick();
    expect(titles()).toEqual(before);

    // Networks: the second one moves to the top.
    if (app.sidebar.length > 1) {
      const second = app.sidebar[1]!.net.id;
      await be.stepNetwork(second, true);
      await tick();
      expect(app.sidebar[0]!.net.id).toBe(second);
      expect(app.order[0]!.dto.id).toEqual({ kind: "network", network: second });
    }
  });

  it("keeps you on a renamed channel (same buffer: a channel is its group) with its lines, members and thread", async () => {
    const { be, app } = await boot();
    const general = app.current!;
    const oldKey = bufferKey(general.dto.id);
    const root = general.lines.find((l) => l.reply_count > 0)!;
    await app.openThread(general.dto.id, root.id!);
    await app.refreshMembers(general.dto.id);
    const before = general.lines.length;
    const id = await be.renameChannel(general.dto.id, "lobby");
    await tick();
    expect(id).toEqual(general.dto.id);
    expect(app.currentKey).toBe(oldKey);
    expect(app.current).toBe(general); // same view
    expect(app.current!.dto.title).toBe("#lobby");
    expect(app.current!.lines.length).toBe(before + 1); // + "renamed" notice
    expect(app.current!.lines.at(-1)!.text).toBe("tahlequah renamed #general to #lobby");
    expect(app.current!.lines.every((l) => bufferKey(l.buffer) === oldKey)).toBe(true);
    expect(app.members[oldKey]?.length).toBeGreaterThan(0);
    expect(app.thread?.buffer).toEqual(id);
    // live lines keep arriving in the moved view
    await be.send(id, "still here", null);
    await tick();
    expect(app.current!.lines.some((l) => l.text === "still here")).toBe(true);
  });

  it("renaming another channel leaves the selection alone and moves any dialog about it", async () => {
    const { be, app } = await boot();
    const shallows = app.view(key(app, "#shallows"))!;
    app.open({ kind: "channel_settings", channel: shallows.dto.id });
    const dialog = app.dialog;
    await be.renameChannel(shallows.dto.id, "#workshop");
    expect(app.current!.dto.title).toBe("#general");
    expect(app.dialog).toBe(dialog); // not replaced, so it stays mounted
    expect(app.dialog?.channel).toEqual(shallows.dto.id);
    expect(app.order.map((b) => b.dto.title)).toContain("#workshop");
  });

  it("files channels under groups as their mode and group change; folding persists", async () => {
    const { be, app } = await boot();
    const general = app.current!.dto.id;
    await be.setChannelGroup(general, "Projects");
    await be.setChannelInviteOnly(general, true);
    await tick();
    const jpod = app.sidebar[0]!;
    expect(jpod.groups.map((g) => [g.name, g.channels.map((b) => b.dto.title)])).toEqual([
      [null, ["#offshore~n7edv4"]],
      ["Projects", ["#general", "#shallows"]],
    ]);
    expect(app.current!.dto.invite_only).toBe(true);
    app.toggleGroup(jpod.groups[1]!.key!);
    await tick();
    expect(app.groupCollapsed(`${app.networks[0]!.id}/Projects`)).toBe(true);
    expect((await be.getSettings()).collapsed_groups).toEqual([`${app.networks[0]!.id}/Projects`]);
  });
});

describe("line bookkeeping (review M4/M5/L6)", () => {
  it("keeps lines that arrive while a buffer's first page is loading", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    class Slow extends MockBackend {
      slow = false;
      override async historyBefore(...a: Parameters<MockBackend["historyBefore"]>) {
        const page = await super.historyBefore(...a);
        if (this.slow) await gate; // the page was computed before the new line existed
        return page;
      }
    }
    const be = new Slow({ botDelayMs: 0, joinDelayMs: 0 });
    const app = new AppState(be);
    await app.init();
    const k = key(app, "#watch");
    const v = app.view(k)!;
    expect(v.loaded).toBe(false);
    be.slow = true;
    const switching = app.switchTo(k);
    await tick();
    await be.send(v.dto.id, "arrived mid-load", null);
    await tick();
    release();
    await switching;
    const texts = v.lines.map((l) => l.text);
    expect(texts.filter((t) => t === "arrived mid-load").length).toBe(1);
    const seqs = v.lines.filter((l) => !l.local).map((l) => l.seq);
    expect(seqs).toEqual([...seqs].sort((a, b) => a - b));
    expect(v.keys.size).toBe(v.lines.length);
  });

  it("caps a view and re-enables paging for what was dropped", () => {
    const lines = Array.from({ length: 50 }, (_, i) => ({ _k: `s${i}`, seq: i }) as unknown as UiLine);
    const v = { lines, keys: new Set(lines.map((l) => l._k)), before: null, hasOlder: false } as unknown as BufView;
    capView(v, 20);
    expect(v.lines.length).toBe(20);
    expect(v.lines[0]!.seq).toBe(30);
    expect(v.keys.has("s29")).toBe(false);
    expect(v.before).toBe(30);
    expect(v.hasOlder).toBe(true);
  });

  it("trims a view you leave back to its newest page", async () => {
    const { app } = await boot();
    const k = key(app, "#watch");
    await app.switchTo(k);
    const v = app.view(k)!;
    while (v.hasOlder && v.lines.length <= PAGE && (await app.loadOlder(v)) > 0) {
      // page up
    }
    expect(v.lines.length).toBeGreaterThan(PAGE);
    await app.switchTo(key(app, "#general"));
    expect(v.lines.length).toBe(PAGE);
    expect(v.hasOlder).toBe(true);
  });

  it("titles a view first seen through a line from its buffer, not its internal key", async () => {
    const { be, app } = await boot();
    const net = app.networks[0]!.id;
    const group = "5e".repeat(16);
    const buffer = { kind: "channel" as const, network: net, id: group };
    (be as unknown as { emit(e: unknown): void }).emit({
      type: "line",
      line: {
        id: "ab".repeat(32),
        buffer,
        from: null,
        nick: "granny",
        ts_ms: Date.now(),
        kind: "privmsg",
        text: "hello",
        reply_to: null,
        reply_count: 0,
        edited: false,
        reactions: [],
        mine: false,
        mentions_me: false,
        seq: 0,
      },
    });
    await tick();
    // A channel ref carries no name (its title arrives with BufferOpened/Updated).
    const v = app.bufs.find((b) => b.dto.id.kind === "channel" && b.dto.id.id === group);
    expect(v?.dto.title).toBe("channel");
  });
});
