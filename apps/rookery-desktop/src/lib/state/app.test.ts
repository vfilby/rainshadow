// AppState against MockBackend: event handling, unread/mentions, paging, threads, startup.
import { describe, expect, it } from "vitest";
import { bufferKey, MockBackend } from "../api";
import { AppState } from "./app.svelte";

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
    // sidebar: networks in order, channels A–Z, then queries
    expect(app.order.map((b) => b.dto.title)).toEqual(["corvidae", "#general", "#nest", "muninn", "night-watch", "#watch"]);
  });

  it("appends live lines to the current buffer and counts unread elsewhere", async () => {
    const { be, app } = await boot();
    const general = app.current!;
    const q = app.view(key(app, "muninn"))!;
    const before = general.lines.length;
    await be.send(general.dto.id, "hello flock", null);
    await tick();
    expect(general.lines.length).toBeGreaterThanOrEqual(before + 2); // mine + bot reply
    expect(general.lines.at(-2)!.text).toBe("hello flock");
    expect(general.dto.unread).toBe(0);
    // a line in another buffer: unread + mention (every query line counts)
    await be.send(q.dto.id, "you there?", null);
    await tick();
    expect(q.dto.unread).toBeGreaterThan(0);
    expect(app.mentionsOf(q)).toBeGreaterThan(0);
  });

  it("switching marks read and sets the new-messages divider", async () => {
    const { app } = await boot();
    const k = key(app, "muninn");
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
    expect(app.thread?.lines.length).toBe(3);
    await be.send(general.dto.id, "late reply", root.id);
    await tick();
    expect(app.thread?.lines.map((l) => l.text)).toContain("late reply");
    // the root's reply count updated via line_updated
    expect(general.lines.find((l) => l.id === root.id)!.reply_count).toBe(3);
  });

  it("applies reactions and edits from line_updated", async () => {
    const { be, app } = await boot();
    const general = app.current!;
    const id = await be.send(general.dto.id, "typo", null);
    await be.edit(general.dto.id, id, "fixed");
    await be.react(general.dto.id, id, "🪶", false);
    const l = general.lines.find((x) => x.id === id)!;
    expect(l.text).toBe("fixed");
    expect(l.edited).toBe(true);
    expect(l.reactions).toEqual([{ emoji: "🪶", nicks: ["huginn"] }]);
  });

  it("removes a network's buffers when leaving it", async () => {
    const { be, app } = await boot();
    const nw = app.networks.find((n) => n.name === "night-watch")!;
    await app.switchTo(key(app, "#watch"));
    await be.leaveNetwork(nw.id);
    await tick();
    expect(app.networks.map((n) => n.name)).toEqual(["corvidae"]);
    expect(app.bufs.some((b) => b.dto.title === "#watch")).toBe(false);
    expect(app.current?.dto.title).not.toBe("#watch");
  });

  it("shows the startup error and recovers on retry", async () => {
    const { app } = await boot({ locked: true });
    expect(app.ready).toBe(false);
    expect(app.startupError).toMatch(/already open in another rookery client/);
    await app.retry();
    expect(app.startupError).toBeNull();
    expect(app.ready).toBe(true);
  });

  it("stores settings through the backend (clamped)", async () => {
    const { app } = await boot();
    await app.updateSettings({ poll_ms: 10, theme: "dark" });
    expect(app.settings.poll_ms).toBe(250);
    expect(app.settings.theme).toBe("dark");
    app.showNicklist = false;
    await tick();
    expect(app.settings.nicklist_visible).toBe(false);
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
    await be.joinNetwork("rookery://127.0.0.1:7878/join?v=1&tls=0&tok=ab&s=cd&fp=AAAAAAAAAAAAAAAAAAAAAA", "bob");
    app.awaitingJoin = true;
    await app.refreshPending();
    expect(app.pending.length).toBe(1);
    await tick(20);
    expect(app.current?.dto.title).toMatch(/^flock-/);
    expect(app.pending.length).toBe(0);
  });
});
