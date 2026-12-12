// Shell state (REDESIGN §2, §5, §8): navigation history, Catch-up and For you (C14),
// followed threads (C15), notify levels (C17), compared marks (C18), network colours, the
// right column, offline timing and announcements. One instance per AppState (`app.shell`).

import {
  bufferKey,
  type BufferRef,
  type CatchUpDto,
  type ChatLineDto,
  type EventDto,
  type MemberDto,
  type NetworkDto,
  type NotifyLevelDto,
  type ThreadSummaryDto,
} from "../api";
import { errInfo } from "../errors";
import { here } from "../platform";
import type { AppState, BufView } from "./app.svelte";
import { groupForYou, networkColorVar, networkSlot, showBanner, type ForYouItem } from "./shell";

/** `currentKey` while Catch-up is on screen (the GUI's buffer 0). */
export const CATCHUP = "catchup";

const LAST_KEY = "rainshadow.last-buffer.v1";
const HISTORY_MAX = 50;
/** Lines per buffer Catch-up asks the core for. */
const CATCHUP_LINES = 6;

function loadLast(): string | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage.getItem(LAST_KEY) : null;
  } catch {
    return null;
  }
}
function saveLast(key: string): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(LAST_KEY, key);
  } catch {
    // private mode etc.
  }
}

/** Compared state of a member, flattened for the UI (C18). */
export type Compared = "no" | "yes" | "changed";

/** One network's column in Catch-up. */
export interface CatchUpColumn {
  net: NetworkDto;
  forYou: ForYouItem[];
  also: Array<{ view: BufView; newLines: number; last: ChatLineDto | null; speakers: string[]; quiet: boolean }>;
  notices: ChatLineDto[];
}

export interface CatchUpModel {
  sinceMs: number | null;
  columns: CatchUpColumn[];
  notices: ChatLineDto[];
  newLines: number;
  buffers: number;
}

export class ShellState {
  private app: AppState;

  /** Narrow windows (< 700px): the sidebar is an overlay, shown on demand. */
  sidebarOverlay = $state(false);
  /** Catch-up: hide the quiet rows. */
  forYouOnly = $state(false);
  /** The core's catch-up (C14), refreshed as lines arrive. */
  cu = $state<CatchUpDto | null>(null);
  /** Thread summaries by root (C15): following, new replies. */
  threads = $state<Record<string, ThreadSummaryDto>>({});
  /** Thread roots' text, for followed-thread titles before their buffer is loaded. */
  rootText = $state<Record<string, string>>({});
  /** When each unreachable server went out of reach (ms). */
  downSince = $state<Record<string, number>>({});
  /** Ticks once a second while a server is out of reach (banner timing). */
  now = $state(Date.now());
  /** Polite screen-reader announcement (offline / back / queued), never the countdown. */
  announcement = $state("");
  /** The nick card: who, on which network, and the element it hangs off. */
  nickCard = $state<{ network: string; member: MemberDto; anchor: HTMLElement | null } | null>(null);
  /** The buffer before the current one (⌥⇥). */
  previousKey = $state<string | null>(null);

  private backStack: string[] = [];
  private fwdStack: string[] = [];
  private navigating = false;
  private ticker: ReturnType<typeof setInterval> | null = null;
  private lastQueued = 0;
  private refreshTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(app: AppState) {
    this.app = app;
  }

  // ----- navigation -----

  get inCatchUp(): boolean {
    return this.app.currentKey === CATCHUP;
  }

  /** Called by AppState.switchTo for every move: feeds back/forward and ⌥⇥. */
  visited(from: string, to: string): void {
    if (from === to) return;
    this.previousKey = from;
    if (to !== CATCHUP) saveLast(to);
    if (this.navigating) return;
    this.backStack.push(from);
    if (this.backStack.length > HISTORY_MAX) this.backStack.shift();
    this.fwdStack = [];
  }

  private exists(key: string): boolean {
    return key === CATCHUP || !!this.app.view(key);
  }

  async go(key: string): Promise<void> {
    if (key === CATCHUP) return this.showCatchUp();
    this.app.close();
    await this.app.switchTo(key);
  }

  async back(): Promise<void> {
    let k: string | undefined;
    while ((k = this.backStack.pop()) !== undefined && !this.exists(k));
    if (k === undefined) return;
    this.fwdStack.push(this.app.currentKey);
    await this.withoutHistory(() => this.go(k!));
  }

  async forward(): Promise<void> {
    let k: string | undefined;
    while ((k = this.fwdStack.pop()) !== undefined && !this.exists(k));
    if (k === undefined) return;
    this.backStack.push(this.app.currentKey);
    await this.withoutHistory(() => this.go(k!));
  }

  private async withoutHistory(f: () => Promise<void>): Promise<void> {
    this.navigating = true;
    try {
      await f();
    } finally {
      this.navigating = false;
    }
  }

  /** ⌥⇥: the buffer you were just in. */
  async previousBuffer(): Promise<void> {
    const k = this.previousKey;
    if (k && this.exists(k)) await this.go(k);
  }

  /** Buffers in the sidebar's numbered order (⌘1–9, `12↩` in the palette). */
  get numbered(): BufView[] {
    return this.app.sidebar.flatMap((s) => [...s.channels, ...s.queries]);
  }

  numberOf(key: string): number | null {
    const i = this.numbered.findIndex((b) => bufferKey(b.dto.id) === key);
    return i < 0 ? null : i + 1;
  }

  async goNumber(n: number): Promise<boolean> {
    const b = this.numbered[n - 1];
    if (!b) return false;
    await this.go(bufferKey(b.dto.id));
    return true;
  }

  async showCatchUp(): Promise<void> {
    const app = this.app;
    app.close();
    if (app.currentKey !== CATCHUP) {
      app.thread = null;
      this.visited(app.currentKey, CATCHUP);
    }
    app.currentKey = CATCHUP;
    app.syncView();
    await this.refresh();
  }

  /** ⌥A: the next for-you item after the current buffer, else the first. */
  async nextForYou(): Promise<void> {
    const items = this.forYou;
    if (items.length === 0) {
      this.app.toast("nothing for you right now");
      return;
    }
    const cur = this.app.currentKey;
    const i = items.findIndex((it) => bufferKey(it.buffer) === cur);
    await this.open(items[(i + 1) % items.length]!);
  }

  /** Open a for-you item: its buffer, and its thread for thread news. */
  async open(it: ForYouItem): Promise<void> {
    await this.go(bufferKey(it.buffer));
    const root = it.root ?? (it.reason === "reply" ? it.line?.reply_to : null);
    if (root && (it.reason === "followed" || it.reason === "reply")) await this.app.openThread(it.buffer, root);
  }

  /** Launch: Catch-up when something is for you (setting), else the last buffer. */
  async launch(fallback: string): Promise<void> {
    await Promise.all([this.refresh(), this.loadFollowed()]);
    const mode = this.app.settings.catch_up_on_launch ?? "when_for_you";
    if (mode === "always" || (mode === "when_for_you" && this.forYou.length > 0)) return this.showCatchUp();
    const last = loadLast();
    await this.app.switchTo(last && this.app.view(last) ? last : fallback);
  }

  // ----- who can read: one place, the Details sheet -----

  /** Open Details for the current channel or conversation ("who" = Who sees what, or
   *  "members"). The kind pill, the roster's +N, ⌘⇧L, "who?" and /names all land here. */
  openWho(tab: "who" | "members" = "who"): void {
    const id = this.app.current?.dto.id;
    if (!id || (id.kind !== "channel" && id.kind !== "query")) return;
    this.app.open({ kind: "details", channel: id, value: tab });
  }

  /** ⌘⇧L: Details on Members; again closes it. */
  toggleWho(): void {
    if (this.app.dialog?.kind === "details") {
      this.app.close();
      return;
    }
    this.openWho("members");
  }

  // ----- network colours (local, never sent) -----

  netSlot(id: string): number {
    return networkSlot(id, this.app.settings.network_colours ?? {}, this.app.networks.map((n) => n.id));
  }

  netColor(id: string | null | undefined): string {
    return id ? networkColorVar(this.netSlot(id)) : "var(--accent)";
  }

  setNetColor(id: string, slot: number): void {
    void this.app.updateSettings({ network_colours: { ...(this.app.settings.network_colours ?? {}), [id]: slot } });
  }

  // ----- notify levels (C17) -----

  notifyOf(b: BufView | undefined): NotifyLevelDto {
    return b?.dto.notify ?? "all";
  }

  async setNotify(buffer: BufferRef, level: NotifyLevelDto): Promise<void> {
    const app = this.app;
    try {
      await app.backend.setNotify(buffer, level);
      const v = app.view(bufferKey(buffer));
      if (v) v.dto = { ...v.dto, notify: level, for_you: level === "quiet" ? 0 : v.dto.for_you };
      const words = { all: "every line", for_you: "only what's for you", quiet: "nothing (quiet)" }[level];
      this.echo(`${v?.dto.title ?? "this buffer"} tells you about ${words}`, `/notify ${level === "for_you" ? "you" : level}`);
      void this.refresh();
    } catch (e) {
      app.toast(errInfo(e).text);
    }
  }

  // ----- compared marks (C18) -----

  comparedOf(_network: string, m: MemberDto): Compared {
    const c = m.compared;
    if (!c || c.state === "never") return "no";
    return c.state === "yes" ? "yes" : "changed";
  }

  comparedWhen(_network: string, m: MemberDto): number | null {
    const c = m.compared;
    return c && c.state !== "never" ? c.at_ms : null;
  }

  async setCompared(network: string, m: MemberDto, on: boolean): Promise<void> {
    const app = this.app;
    try {
      if (on) await app.backend.markCompared(network, m.nick);
      else await app.backend.unmarkCompared(network, m.nick);
      await app.refreshMembers({ kind: "network", network });
      const cur = app.current?.dto.id;
      if (cur && cur.kind !== "status" && cur.kind !== "network") await app.refreshMembers(cur);
      if (this.nickCard?.member.id === m.id) {
        const fresh = app.members[bufferKey({ kind: "network", network })]?.find((x) => x.id === m.id);
        if (fresh) this.nickCard = { ...this.nickCard, member: fresh };
      }
      this.echo(
        on ? `Marked ${m.nick} as compared, on ${here()} only` : `${m.nick} is no longer marked compared`,
        on ? `/verify ${m.nick}` : `/unverify ${m.nick}`,
      );
    } catch (e) {
      app.toast(errInfo(e).text);
    }
  }

  // ----- echo toasts (keys P6, minus undo) -----

  /** "✓ Filed #shallows under projects · same as typing `/group projects`". */
  echo(text: string, command: string): void {
    this.app.toast(text, 4200, command);
  }

  // ----- For you (nav P3), followed threads (C15), Catch-up (nav P1) -----

  private rootTitle(b: BufferRef, root: string): string {
    const v = this.app.view(bufferKey(b));
    const text = v?.lines.find((x) => x.id === root)?.text ?? this.rootText[root];
    if (!text) return "a thread";
    const words = text.replace(/\s+/g, " ").trim().split(" ");
    return words.slice(0, 4).join(" ") + (words.length > 4 ? "…" : "");
  }

  /** Everything that's for you now, newest first; items leave once seen. */
  get forYou(): ForYouItem[] {
    const app = this.app;
    const cu = this.cu;
    if (!cu) return [];
    const items = groupForYou(
      cu.for_you,
      (b) => {
        if (b.kind === "status") return null;
        const v = app.view(bufferKey(b));
        const net = app.net(b.network);
        return v && net ? { title: v.dto.title, network: net.id, networkName: net.name } : null;
      },
      (b, root) => this.rootTitle(b, root),
    );
    return items.filter((it) => {
      if (it.reason === "followed" && it.root) return (this.threads[it.root]?.new_replies ?? 1) > 0;
      const v = app.view(bufferKey(it.buffer));
      return !!v && v.dto.for_you > 0;
    });
  }

  /** Threads I follow (C15) and which have new replies. */
  async loadFollowed(): Promise<void> {
    try {
      for (const t of await this.app.backend.followedThreads()) this.onThread(t);
    } catch {
      // startup error etc.
    }
  }

  /** A thread summary from the core: keep `app.threadInfo` / `threadNew` in step with it. */
  private onThread(t: ThreadSummaryDto): void {
    const app = this.app;
    this.threads = { ...this.threads, [t.root]: t };
    app.threadInfo[`${bufferKey(t.buffer)}|${t.root}`] = t;
    const open = app.thread?.root === t.root;
    if (t.new_replies > 0 && !open && !app.threadNew.has(t.root)) app.threadNew = new Set(app.threadNew).add(t.root);
    if (t.new_replies === 0 && app.threadNew.has(t.root)) {
      const n = new Set(app.threadNew);
      n.delete(t.root);
      app.threadNew = n;
    }
    if (t.following && t.new_replies > 0 && !this.rootText[t.root]) void this.fetchRoot(t.buffer, t.root);
  }

  private async fetchRoot(b: BufferRef, root: string): Promise<void> {
    try {
      const ls = await this.app.backend.thread(b, root);
      const r = ls.find((l) => l.id === root);
      if (r) this.rootText = { ...this.rootText, [root]: r.text };
    } catch {
      // gone
    }
  }

  onEvent(e: EventDto): void {
    switch (e.type) {
      case "line":
        if (!e.line.mine) this.scheduleRefresh();
        break;
      case "buffer_updated":
      case "buffer_closed":
      case "network_left":
        this.scheduleRefresh();
        break;
      case "thread_updated":
        this.onThread(e.thread);
        this.scheduleRefresh();
        break;
      case "compared_key_changed":
        this.app.toast(`${e.nick}'s key changed since you compared. Compare again before trusting it.`, 8000);
        break;
      case "server_status":
        this.onReach(e.url, e.reachable, null);
        break;
      case "connectivity":
        this.onReach(e.server_url, e.online, e.online ? null : e.since_ms);
        this.onQueued();
        break;
    }
  }

  private scheduleRefresh(): void {
    if (this.refreshTimer || !this.app.ready) return;
    this.refreshTimer = setTimeout(() => {
      this.refreshTimer = null;
      void this.refresh();
    }, 300);
  }

  /** Ask the core what's new and what's for you (C14). */
  async refresh(): Promise<void> {
    try {
      this.cu = await this.app.backend.catchUp(CATCHUP_LINES);
    } catch {
      // startup error, locked: keep what we had
    }
  }

  /** Catch-up's columns, from the core's catch-up and what the sidebar knows. */
  get catchUp(): CatchUpModel | null {
    const app = this.app;
    const cu = this.cu;
    if (!cu) return null;
    const forYou = this.forYou;
    const columns: CatchUpColumn[] = [];
    let newLines = 0;
    let buffers = 0;
    let sinceMs: number | null = null;
    let notices: ChatLineDto[] = [];
    for (const b of cu.buffers) {
      if (b.since_ms > 0 && b.new_lines > 0 && (sinceMs === null || b.since_ms < sinceMs)) sinceMs = b.since_ms;
      if (b.buffer.id.kind === "status") notices = b.lines.filter((l) => !l.mine).slice(-4);
    }
    for (const net of app.networks) {
      const items = forYou.filter((i) => i.network === net.id);
      const also: CatchUpColumn["also"] = [];
      let netNotices: ChatLineDto[] = [];
      for (const b of cu.buffers) {
        const id = b.buffer.id;
        if (id.kind === "status" || id.network !== net.id) continue;
        if (id.kind === "network") {
          netNotices = b.lines.filter((l) => l.kind === "notice").slice(-3);
          continue;
        }
        const v = app.view(bufferKey(id));
        if (!v || v.dto.unread === 0) continue;
        newLines += b.new_lines;
        buffers++;
        const k = bufferKey(id);
        if (items.some((i) => bufferKey(i.buffer) === k && i.reason !== "followed")) continue;
        const theirs = b.lines.filter((l) => !l.mine && l.kind !== "notice");
        also.push({
          view: v,
          newLines: b.new_lines,
          last: theirs.at(-1) ?? null,
          speakers: [...new Set(theirs.map((l) => l.nick).reverse())],
          quiet: b.buffer.notify === "quiet",
        });
      }
      if (items.length || also.length || netNotices.length) columns.push({ net, forYou: items, also, notices: netNotices });
    }
    return { sinceMs, columns, notices, newLines, buffers };
  }

  /** "Done here": mark every buffer of a network read (this Mac only). */
  async doneWith(network: string): Promise<void> {
    const app = this.app;
    try {
      await app.backend.markAllRead(network);
    } catch (e) {
      app.toast(errInfo(e).text);
    }
    for (const v of app.bufs) {
      if (v.dto.id.kind !== "status" && v.dto.id.network === network) v.dto = { ...v.dto, unread: 0, mentions: 0, for_you: 0 };
    }
    await Promise.all([this.refresh(), this.loadFollowed()]);
  }

  async markAllRead(): Promise<void> {
    const app = this.app;
    try {
      await app.backend.markAllRead(null);
    } catch (e) {
      app.toast(errInfo(e).text);
    }
    for (const v of app.bufs) v.dto = { ...v.dto, unread: 0, mentions: 0, for_you: 0 };
    await Promise.all([this.refresh(), this.loadFollowed()]);
  }

  // ----- offline (REDESIGN §8) -----

  private onReach(url: string, reachable: boolean, since: number | null): void {
    const was = this.downSince[url];
    const names = this.networksOn(url);
    const label = names.length ? names.join(" and ") : url.replace(/^https?:\/\//, "");
    if (!reachable) {
      if (was === undefined) {
        this.downSince = { ...this.downSince, [url]: since ?? Date.now() };
        this.announcement = `${label} is out of reach. Messages wait on ${here()} until it's back.`;
      } else if (since !== null && since < was) {
        this.downSince = { ...this.downSince, [url]: since };
      }
      this.startTicker();
    } else if (was !== undefined) {
      const next = { ...this.downSince };
      delete next[url];
      this.downSince = next;
      this.announcement = `${label} is back.`;
      if (Object.keys(next).length === 0) this.stopTicker();
    }
  }

  private onQueued(): void {
    const q = this.app.queued;
    if (q !== this.lastQueued && q > 0) this.announcement = `${q} ${q === 1 ? "message" : "messages"} waiting to go out`;
    this.lastQueued = q;
  }

  /** Pick up servers that were already out of reach at startup. */
  async initConnectivity(): Promise<void> {
    try {
      for (const c of await this.app.backend.connectivity()) if (!c.online) this.onReach(c.url, false, c.since_ms);
    } catch {
      // startup error etc.
    }
  }

  private startTicker(): void {
    if (this.ticker) return;
    this.now = Date.now();
    this.ticker = setInterval(() => (this.now = Date.now()), 1000);
  }

  private stopTicker(): void {
    if (this.ticker) clearInterval(this.ticker);
    this.ticker = null;
  }

  /** Servers whose outage is long or hard enough for the banner. */
  get bannerServers(): string[] {
    return Object.entries(this.downSince)
      .filter(([, since]) => showBanner({ offlineSince: since, now: this.now, lastError: this.app.lastNetworkError }))
      .map(([u]) => u);
  }

  /** Network names on a server (for "jpod is out of reach"). */
  networksOn(url: string): string[] {
    return this.app.networks.filter((n) => n.server_url === url).map((n) => n.name);
  }

  destroy(): void {
    this.stopTicker();
    if (this.refreshTimer) clearTimeout(this.refreshTimer);
  }
}
