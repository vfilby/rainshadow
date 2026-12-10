// Offline handling in AppState and friendly error text (user item c).
import { describe, expect, it, vi } from "vitest";
import { MockBackend, type EventDto } from "../api";
import { errInfo } from "../errors";
import { AppState, errText } from "./app.svelte";

const tick = (ms = 5) => new Promise((r) => setTimeout(r, ms));

async function boot(opts: ConstructorParameters<typeof MockBackend>[0] = {}) {
  const be = new MockBackend({ botDelayMs: 0, joinDelayMs: 0, ...opts });
  const app = new AppState(be);
  await app.init();
  await tick();
  return { be, app };
}

const RAW =
  "transport: network error: error sending request for url (http://chat.example.net:7878/v1/info): client error (Connect): tcp connect error: No route to host (os error 65) (macOS may be blocking local network access for this app: System Settings → Privacy & Security → Local Network, allow your terminal or rainshadow.app, then restart it)";

describe("friendly errors", () => {
  it("never shows raw transport errors; keeps them as detail", () => {
    const i = errInfo({ kind: "transport", message: RAW });
    expect(i.text).toMatch(/^Can't reach chat\.example\.net\./);
    expect(i.text).toMatch(/local network/i);
    expect(i.text).not.toMatch(/transport:/);
    expect(i.detail).toBe(RAW);
    expect(i.offline).toBe(true);
    expect(errText({ kind: "transport", message: RAW })).toBe(i.text);
  });

  it("phrases refused write keys, refused creation tickets and core Offline errors", () => {
    expect(errText("transport: unauthorized (the server refused this network's write key)")).toMatch(
      /refused this network's write key.*removed from the network/,
    );
    const t = errInfo({ kind: "transport", message: "transport: the server refused the creation ticket (unknown, already used or expired)" });
    expect(t.text).toMatch(/refused this creation link.*Ask the server's owner for a new one/);
    expect(t.offline).toBe(false);
    const o = errInfo({ kind: "offline", message: "mini:7878 is offline; /join needs the server, try again when it's back" });
    expect(o.text).toBe("mini:7878 is offline; /join needs the server, try again when it's back");
    expect(errInfo({ kind: "offline", message: "server unreachable" }).text).toBe("You're offline: server unreachable");
    expect(o.offline).toBe(true);
  });

  it("passes ordinary messages through unchanged", () => {
    const i = errInfo({ kind: "not_permitted", message: "not permitted: only ops can invite" });
    expect(i).toEqual({ text: "not permitted: only ops can invite", detail: null, offline: false });
  });
});

describe("toasts", () => {
  it("dedupe: the same text bumps a count instead of stacking", async () => {
    vi.useFakeTimers();
    try {
      const app = new AppState(new MockBackend({ botDelayMs: 0 }));
      app.toast("can't reach the server");
      app.toast("can't reach the server");
      app.toast("can't reach the server");
      app.toast("something else");
      expect(app.toasts.map((t) => [t.text, t.count])).toEqual([
        ["can't reach the server", 3],
        ["something else", 1],
      ]);
      vi.advanceTimersByTime(3000);
      expect(app.toasts).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("AppState offline", () => {
  it("repeated error events show once; network errors go to the banner, not the buffer", async () => {
    const { app } = await boot();
    const status = app.view("status")!;
    const before = status.lines.length;
    const ev = (text: string): EventDto => ({ type: "error", buffer: null, text });
    for (let i = 0; i < 5; i++) app.onEvent(ev("transport: unauthorized (the server refused this network's write key)"));
    expect(status.lines.length).toBe(before + 1);
    expect(status.banner).toMatch(/write key/);
    for (let i = 0; i < 5; i++) app.onEvent(ev(RAW));
    expect(status.lines.length).toBe(before + 1);
    expect(app.lastNetworkError).toBe(RAW);
  });

  it("tracks connectivity, queued count and retry timing; back online toasts once", async () => {
    const { be, app } = await boot({ offline: true });
    expect(app.offlineServers).toEqual(["http://127.0.0.1:7878"]);
    expect(app.serverStatus["http://127.0.0.1:7878"]?.next_retry_ms).toBeGreaterThan(Date.now());
    const general = app.current!;
    const id = await be.send(general.dto.id, "queued hello", null);
    await tick();
    expect(app.queued).toBe(1);
    expect(general.lines.find((l) => l.id === id)?.state).toBe("pending");
    expect(app.networkOffline(general.dto.id.kind === "status" ? null : general.dto.id.network)).toBe(true);

    be.setReachable(true);
    await tick();
    expect(app.offlineServers).toEqual([]);
    expect(app.queued).toBe(0);
    expect(general.lines.find((l) => l.id === id)?.state).toBe("sent");
    expect(app.toasts.filter((t) => t.text === "Back online")).toHaveLength(1);
  });

  it("retrying a failed line requeues the same message", async () => {
    const { be, app } = await boot({ offline: true });
    const general = app.current!;
    const id = await be.send(general.dto.id, "try me", null);
    await tick();
    be.failPending(id, "rejected");
    await tick();
    const failed = general.lines.find((l) => l.id === id)!;
    expect(failed.state).toBe("failed");
    expect(failed.failure).toBe("rejected");
    await app.retryFailed(failed);
    await tick();
    expect(general.lines.filter((l) => l.text === "try me").map((l) => [l.id, l.state])).toEqual([[id, "pending"]]);
    be.setReachable(true);
    await tick();
    expect(general.lines.find((l) => l.id === id)?.state).toBe("sent");
  });

  it("discarding a failed line removes it for good", async () => {
    const { be, app } = await boot({ offline: true });
    const general = app.current!;
    const id = await be.send(general.dto.id, "never mind", null);
    await tick();
    be.failPending(id, "rejected");
    await tick();
    await app.discardPending(general.lines.find((l) => l.id === id)!);
    await tick();
    expect(general.lines.some((l) => l.id === id)).toBe(false);
    // a reload doesn't bring it back: core dropped it
    await app.reloadCurrent();
    expect(general.lines.some((l) => l.id === id)).toBe(false);
  });
});
