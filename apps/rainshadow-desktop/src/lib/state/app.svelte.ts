// App state (Svelte 5 runes). One instance per window, fed by backend queries plus the
// core event stream (GUI.md §2.4: render from events; same model as the TUI's App).

import type {
  AppInfoDto,
  Backend,
  BufferDto,
  BufferRef,
  ChatLineDto,
  EventDto,
  MemberDto,
  NetworkDto,
  PendingJoinDto,
  ServerDto,
  SettingsDto,
  ThreadSummaryDto,
  UpdateCheckDto,
  UpdateDto,
  HistoryTransferDto,
} from "../api";
import { bufferKey, DEFAULT_SETTINGS, sameBuffer } from "../api";
import { applyActivity, dropBuffer, placeActivity, threadActivity, type ActivityMap, type ActivityPlacement, type ShownLine } from "../activity";
import { isNewer } from "../version";
import { applySettings, zoomStep } from "./settings";
import { CATCHUP, ShellState } from "./shell.svelte";
import { errInfo } from "../errors";
import { keys, setOs } from "../platform";

export const PAGE = 200;
/** Most lines one view keeps in memory; older ones are dropped and re-paged on demand. */
export const MAX_LINES = 3000;

/** A line as held by the UI: the DTO plus a stable render key (core `seq`, or local). */
export type UiLine = ChatLineDto & { _k: string; local?: boolean };

export interface BufView {
  dto: BufferDto;
  lines: UiLine[];
  /** Render keys of `lines`, for O(1) dedupe. Keep in sync via the helpers below. */
  keys: Set<string>;
  /** Lines that arrived while the first page was loading; merged by seq when it lands. */
  pending: UiLine[];
  loaded: boolean;
  loading: boolean;
  /** Paging cursor for historyBefore; null = start of history reached. */
  before: number | null;
  hasOlder: boolean;
  /** Render key of the first unread line when the buffer was opened ("new messages"). */
  dividerKey: string | null;
  /** Background error for this buffer (dismissible). */
  banner: string | null;
  /** Raw text behind `banner`, for a Details disclosure. */
  bannerDetail?: string | null;
}

export interface ThreadView {
  buffer: BufferRef;
  root: string;
  lines: UiLine[];
  loading: boolean;
}

export type DialogKind =
  | "dev"
  | "create_network"
  | "join_network"
  | "invite"
  | "new_channel"
  | "directory"
  | "invite_to_channel"
  | "settings"
  | "switcher"
  | "whois"
  | "search"
  | "help"
  | "leave_network"
  | "channel_settings"
  /** Channel Details sheet (REDESIGN §6): `value` picks the tab (who/members/files/settings). */
  | "details"
  /** What the server sees (trust P6): `network`, `value` picks the tab (server/network/mac). */
  | "privacy"
  /** The keys sheet (⌘/; keys P8). */
  | "keys"
  /** Add another of my devices (`/device link`): `network`, `link` is the link just made. */
  | "device_link"
  /** ⌘Q / close while history for a newly linked device is still going out: confirm first. */
  | "quit"
  /** The recovery key, shown once (SPEC §3.3): `value` is the key, `flag` = it replaced an old one. */
  | "recovery_key"
  /** A recovery link for a member who lost every device: `network`, `nick`, `link`. */
  | "recovery_link"
  /** `/device remove` where gating is on: `network`, `value` = the device; asks for the key. */
  | "device_remove"
  /** A webhook's link (`/hook add`, `/hook link`): `channel`, `value` = its name, `link`, `flag` = just made. */
  | "hook_link";

export interface DialogState {
  kind: DialogKind;
  /** Network the dialog acts on, when it has one. */
  network?: string;
  /** Channel for invite_to_channel and channel_settings. */
  channel?: BufferRef;
  /** Prefill (join link, channel or network name, search query, …). */
  value?: string;
  nick?: string;
  /** Prefill for create_network: a creation link. For device_link: the device link to show. */
  link?: string;
  /** search: this buffer (⌘F) or everything on this Mac (⌘⇧F). */
  scope?: "buffer" | "all";
  /** A yes/no the dialog needs (recovery_key: the key replaced an old one). */
  flag?: boolean;
}

export interface ServerStatus {
  reachable: boolean;
  last_ok_ms: number | null;
  /** When core will try again (ms since epoch), if it said. */
  next_retry_ms?: number | null;
}

/** One sidebar section of a network's channels: `name` null = the unnamed one at the top. */
export interface ChannelGroup {
  name: string | null;
  /** Key for `settings.collapsed_groups` (`<network>/<section>`); null when unnamed. */
  key: string | null;
  channels: BufView[];
}

/** Channels in my layout's order (the core's `sort`, SPEC §8.10), cut into their sections:
 *  my own, else each channel's shared group. The core keeps a section's channels together. */
export function groupChannels(network: string, channels: BufView[]): ChannelGroup[] {
  const out: ChannelGroup[] = [];
  for (const b of [...channels].sort((a, c) => a.dto.sort - c.dto.sort || a.dto.title.localeCompare(c.dto.title))) {
    const name = b.dto.section || null;
    const last = out[out.length - 1];
    if (last && last.name === name) last.channels.push(b);
    else out.push({ name, key: name === null ? null : `${network}/${name}`, channels: [b] });
  }
  return out;
}

export interface Toast {
  id: number;
  text: string;
  /** How many times this text was raised while visible (shown as ×n when > 1). */
  count?: number;
  /** Echo toast (keys P6): the slash command the GUI action equals ("same as typing …"). */
  command?: string;
}

/** Normalise a rejection (ErrorDto, Error, string) to friendly display text (never raw
 *  transport errors; see lib/errors.ts). Use `errDetail` for the raw text. */
export function errText(e: unknown): string {
  return errInfo(e).text;
}

/** The raw error behind `errText`, when it differs (for a "Details" disclosure). */
export function errDetail(e: unknown): string | null {
  return errInfo(e).detail;
}

export function errKind(e: unknown): string | null {
  return e && typeof e === "object" && "kind" in e ? String((e as { kind: unknown }).kind) : null;
}

let localCounter = 0;

/** Core lines in seq order, local info lines kept after them in arrival order. */
function mergeLines(a: UiLine[], b: UiLine[]): { lines: UiLine[]; keys: Set<string> } {
  const keys = new Set<string>();
  const core: UiLine[] = [];
  const local: UiLine[] = [];
  for (const l of [...a, ...b]) {
    if (keys.has(l._k)) continue;
    keys.add(l._k);
    (l.local ? local : core).push(l);
  }
  core.sort((x, y) => x.seq - y.seq);
  return { lines: [...core, ...local], keys };
}

/** Drop the oldest lines beyond `max`; paging (historyBefore) brings them back. */
export function capView(v: BufView, max: number = MAX_LINES): void {
  const excess = v.lines.length - max;
  if (excess <= 0) return;
  const dropped = v.lines.splice(0, excess);
  for (const l of dropped) v.keys.delete(l._k);
  const first = v.lines.find((l) => !l.local);
  if (first) {
    v.before = first.seq;
    v.hasOlder = true;
  }
}
export function keyed(l: ChatLineDto): UiLine {
  const u = l as UiLine;
  if (!u._k) u._k = `s${l.seq}`;
  return u;
}

export class AppState {
  readonly backend: Backend;

  ready = $state(false);
  /** Core couldn't open the data dir (e.g. the TUI has it): blocking screen + Retry. */
  startupError = $state<string | null>(null);
  retrying = $state(false);
  fatal = $state<string | null>(null);
  /** The data dir is encrypted and waiting for its passcode (unlock screen). */
  locked = $state(false);
  /** The unlock screen offers Touch ID. */
  touchIdUnlock = $state(false);
  unlocking = $state(false);
  /** The data dir is new: the one-time setup screen (encrypt it, or continue without). */
  needsSetup = $state(false);
  /** Touch ID unlock can be set up here (the setup screen's toggle; macOS only). */
  touchIdAvailable = $state(false);
  minPasscodeLen = $state(8);
  settingUp = $state(false);

  version = $state("");
  /** A newer release than this build (update.rs), and whether "Later" hid its banner. */
  update = $state<UpdateDto | null>(null);
  /** The newest release the last check found, newer than this build or not. Every push
   *  releases everything under one version, so a server older than this needs updating. */
  latestRelease = $state<string | null>(null);
  updateDismissed = $state(false);
  dataDir = $state("");
  /** RAINSHADOW_DATA_DIR pins the data dir: the locked screen can't offer another one. */
  dataDirPinned = $state(false);
  pollMs = $state(2000);

  servers = $state<ServerDto[]>([]);
  networks = $state<NetworkDto[]>([]);
  /** History owed to / sent to my other devices from this Mac, this run (SPEC §8.10). */
  historyTransfers = $state<HistoryTransferDto[]>([]);
  bufs = $state<BufView[]>([]);
  currentKey = $state<string>("status");
  thread = $state<ThreadView | null>(null);
  /** Thread roots (msgid) with replies that arrived while their thread wasn't open. */
  threadNew = $state(new Set<string>());
  /** Members per buffer key (current buffer and anything the UI asked for). */
  members = $state<Record<string, MemberDto[]>>({});
  pending = $state<PendingJoinDto[]>([]);
  serverStatus = $state<Record<string, ServerStatus>>({});
  /** Messages waiting in core's outbox (sent when the server is back). */
  queued = $state(0);
  private queuedBy: Record<string, number> = {};
  /** Raw text of the most recent connectivity error (offline banner's Details). */
  lastNetworkError = $state<string | null>(null);
  dialog = $state<DialogState | null>(null);
  toasts = $state<Toast[]>([]);
  settings = $state<SettingsDto>({ ...DEFAULT_SETTINGS });
  windowFocused = $state(true);
  /** A /network join is in flight; switch to the network when it arrives. */
  awaitingJoin = $state(false);
  /** First run stays on screen (its waiting room) until `network_joined` (audit F1). */
  firstRunHold = $state(false);
  /** Bumped on every `directory_changed`: open directory/channel dialogs re-query. */
  directoryRev = $state(0);
  /** Composer requests (prefill, edit, open the file picker), consumed by the main Composer. */
  composerRequest = $state<{ text?: string; edit?: { id: string; text: string }; pick?: boolean; n: number } | null>(null);
  /** Inline image previews: msgid → blob URL (or the failure), fetched once per session. */
  private previews = new Map<string, Promise<string>>();
  /** Files saved this session: msgid → the path written (the card's Open and Show in Finder). */
  savedFiles = $state<Record<string, string>>({});
  /** My picture's content ID (SPEC §8.14), one for every network; null = the default orca. */
  myAvatar = $state<string | null>(null);

  private pendingSwitch: string | null = null;
  private offs: Array<() => void> = [];
  private toastSeq = 0;
  private toastTimers = new Map<number, ReturnType<typeof setTimeout>>();
  private readTimer: ReturnType<typeof setTimeout> | null = null;
  /** The current buffer got lines while on screen; core still counts them unread. */
  private pendingRead = false;

  /** Navigation, Catch-up, For you, right column, offline timing (REDESIGN §2, §5, §8). */
  readonly shell: ShellState;

  constructor(backend: Backend) {
    this.backend = backend;
    this.shell = new ShellState(this);
  }

  // ----- derived -----

  get current(): BufView | undefined {
    return this.bufs.find((b) => bufferKey(b.dto.id) === this.currentKey);
  }

  get firstRun(): boolean {
    if (!this.ready) return false;
    return this.firstRunHold || (this.servers.length === 0 && this.networks.length === 0 && this.pending.length === 0);
  }

  get showIds(): boolean {
    return this.settings.show_msgids;
  }
  set showIds(v: boolean) {
    void this.updateSettings({ show_msgids: v });
  }

  net(id: string | null | undefined): NetworkDto | undefined {
    return id ? this.networks.find((n) => n.id === id) : undefined;
  }

  myNick(network: string | null | undefined): string | null {
    return this.net(network)?.my_nick ?? null;
  }

  view(key: string): BufView | undefined {
    return this.bufs.find((b) => bufferKey(b.dto.id) === key);
  }

  mentionsOf(b: BufView): number {
    return b.dto.mentions;
  }

  /** Sidebar order: networks in my order; under each, channels in my layout (sections, see
   *  `groupChannels`) then queries by activity. `channels` is `groups` flattened. */
  get sidebar(): Array<{
    net: NetworkDto;
    netBuf: BufView | undefined;
    groups: ChannelGroup[];
    channels: BufView[];
    queries: BufView[];
  }> {
    return [...this.networks].sort((a, b) => a.sort - b.sort).map((net) => {
      const mine = this.bufs.filter((b) => b.dto.id.kind !== "status" && b.dto.id.network === net.id);
      const groups = groupChannels(
        net.id,
        mine.filter((b) => b.dto.id.kind === "channel"),
      );
      return {
        net,
        netBuf: mine.find((b) => b.dto.id.kind === "network"),
        groups,
        channels: groups.flatMap((g) => g.channels),
        queries: mine
          .filter((b) => b.dto.id.kind === "query")
          .sort((a, b) => b.dto.last_activity_ms - a.dto.last_activity_ms || a.dto.title.localeCompare(b.dto.title)),
      };
    });
  }

  /** Rearrange my sidebar (SPEC §8.10); the core's buffer_updated / network_updated events
   *  bring the new places. A refusal shows as a toast. */
  async arrange(f: (be: Backend) => Promise<void>): Promise<void> {
    try {
      await f(this.backend);
    } catch (e) {
      this.toast(errText(e));
    }
  }

  /** ⌥⌘↑ / ⌥⌘↓: the current channel (or network) one place up or down. */
  async moveHere(up: boolean): Promise<void> {
    const b = this.current?.dto.id;
    if (b?.kind === "channel") return this.arrange((be) => be.stepChannel(b, up));
    if (b?.kind === "network") return this.arrange((be) => be.stepNetwork(b.network, up));
  }

  /** Buffers in sidebar order (for ⌘1..9 and ⌘[ / ⌘]). */
  get order(): BufView[] {
    const out: BufView[] = [];
    for (const s of this.sidebar) {
      if (s.netBuf) out.push(s.netBuf);
      out.push(...s.channels, ...s.queries);
    }
    return out;
  }

  // ----- lifecycle -----

  /** Start up: app info first; a startup error blocks everything until Retry. */
  async init(): Promise<void> {
    this.fatal = null;
    try {
      for (const off of this.offs) off();
      this.offs = [await this.backend.onEvent((e) => this.onEvent(e))];
      try {
        this.settings = await this.backend.getSettings();
      } catch {
        // keep defaults
      }
      applySettings(this.settings);
      const info = await this.backend.appInfo();
      this.version = info.version;
      void this.backend.updateStatus().then(
        (c) => c && this.setUpdateCheck(c),
        () => {},
      );
      this.dataDirPinned = info.data_dir_from_env;
      await this.applyInfo(info);
    } catch (e) {
      this.fatal = errText(e);
    }
  }

  /** Follow app info: startup error, unlock and setup screens block; otherwise start. */
  private async applyInfo(info: AppInfoDto): Promise<void> {
    setOs(info.os);
    this.dataDir = info.data_dir;
    this.pollMs = info.poll_ms;
    this.startupError = info.startup_error;
    this.locked = info.locked;
    this.touchIdUnlock = info.touch_id_unlock;
    this.needsSetup = info.needs_setup;
    this.touchIdAvailable = info.touch_id_available;
    this.minPasscodeLen = info.min_passcode_len;
    if (!info.startup_error && !info.locked && !info.needs_setup) await this.start();
  }

  /** Setup screen (new data dir): encrypt it with `passcode` (and optionally Touch ID), or
   *  `null` to continue without encryption. Returns an error to show. Touch ID failing
   *  doesn't undo the encryption: it's a toast, and Settings → Encryption can retry. */
  async setUp(passcode: string | null, touchId = false): Promise<string | null> {
    this.settingUp = true;
    try {
      const info = passcode === null ? await this.backend.skipEncryption() : await this.backend.setupEncryption(passcode);
      if (passcode !== null && touchId && !info.startup_error) {
        try {
          await this.backend.setTouchId(true);
        } catch (e) {
          this.toast(`Touch ID unlock isn't on: ${errText(e)}. Try again in Settings → Encryption.`);
        }
      }
      await this.applyInfo(info);
      return null;
    } catch (e) {
      return errText(e);
    } finally {
      this.settingUp = false;
    }
  }

  /** Retry opening the data dir after the other client quit. */
  async retry(): Promise<void> {
    this.retrying = true;
    try {
      await this.applyInfo(await this.backend.retryStartup());
    } catch (e) {
      this.startupError = errText(e);
    } finally {
      this.retrying = false;
    }
  }

  /** Locked screen: run on another data dir (a separate identity) instead of waiting. */
  async useDataDir(path: string | null): Promise<string | null> {
    this.retrying = true;
    try {
      await this.applyInfo(await this.backend.useDataDir(path));
      return null;
    } catch (e) {
      return errText(e);
    } finally {
      this.retrying = false;
    }
  }

  /** Unlock screen: passcode, or Touch ID (`passcode` null). Returns an error to show. */
  async unlock(passcode: string | null): Promise<string | null> {
    this.unlocking = true;
    try {
      const info = passcode === null ? await this.backend.unlockTouchId() : await this.backend.unlock(passcode);
      await this.applyInfo(info);
      return null;
    } catch (e) {
      return errText(e);
    } finally {
      this.unlocking = false;
    }
  }

  private async start(): Promise<void> {
    await this.reload();
    await this.refreshConnectivity();
    // A join from first run that's still waiting: back to its waiting room (audit F1).
    if (this.networks.length === 0 && this.pending.length > 0) this.firstRunHold = true;
    this.ready = true;
    await this.shell.initConnectivity();
    const first = this.order.find((b) => b.dto.id.kind === "channel") ?? this.order[0];
    await this.shell.launch(first ? bufferKey(first.dto.id) : "status");
  }

  destroy() {
    for (const off of this.offs) off();
    this.offs = [];
    this.shell.destroy();
  }

  /** Re-query everything (startup, `resync`). Keeps loaded lines for buffers that remain. */
  async reload(): Promise<void> {
    const [servers, networks, bufs, transfers] = await Promise.all([
      this.backend.servers(),
      this.backend.networks(),
      this.backend.buffers(),
      this.backend.historyTransfers().catch(() => [] as HistoryTransferDto[]),
    ]);
    this.servers = servers;
    this.networks = networks;
    this.historyTransfers = transfers;
    const old = new Map(this.bufs.map((b) => [bufferKey(b.dto.id), b]));
    this.bufs = bufs.map((dto) => {
      const prev = old.get(bufferKey(dto.id));
      if (prev) {
        prev.dto = dto;
        return prev;
      }
      return this.newView(dto);
    });
    await this.refreshPending();
    void this.refreshMyAvatar();
    if (this.currentKey !== "status" && this.currentKey !== CATCHUP && !this.view(this.currentKey)) this.currentKey = "status";
  }

  private newView(dto: BufferDto): BufView {
    return {
      dto,
      lines: [],
      keys: new Set(),
      pending: [],
      loaded: false,
      loading: false,
      before: null,
      hasOlder: false,
      dividerKey: null,
      banner: null,
    };
  }

  /** Title for a view first seen through one of its lines (before its BufferOpened). */
  private titleFor(line: UiLine): string {
    const b = line.buffer;
    switch (b.kind) {
      case "channel":
        return "channel"; // a channel is its group; its name comes with BufferOpened
      case "query":
        return line.mine ? "query" : line.nick;
      case "network":
        return this.networks.find((n) => n.id === b.network)?.name ?? "network";
      default:
        return "status";
    }
  }

  async refreshPending(): Promise<void> {
    try {
      this.pending = await this.backend.pendingJoins();
    } catch {
      // ignore
    }
  }

  async refreshNetworks(): Promise<void> {
    this.networks = await this.backend.networks();
  }

  async refreshServers(): Promise<void> {
    this.servers = await this.backend.servers();
  }

  async refreshMembers(buffer: BufferRef): Promise<MemberDto[]> {
    if (buffer.kind === "status") return [];
    try {
      const ms = await this.backend.names(buffer);
      this.members[bufferKey(buffer)] = ms;
      return ms;
    } catch {
      return this.members[bufferKey(buffer)] ?? [];
    }
  }

  /** Network members (completion, quick switcher). */
  async networkMembers(network: string): Promise<MemberDto[]> {
    const k = bufferKey({ kind: "network", network });
    return this.members[k] ?? this.refreshMembers({ kind: "network", network });
  }

  // ----- events -----

  onEvent(e: EventDto): void {
    this.shell.onEvent(e);
    this.onConversationEvent(e);
    switch (e.type) {
      case "line":
        this.ingestLine(keyed({ ...e.line }));
        break;
      case "line_updated":
        this.updateLine(keyed({ ...e.line }));
        break;
      case "line_removed":
        this.removeLine(e.buffer, e.id);
        break;
      case "buffer_opened": {
        const k = bufferKey(e.buffer.id);
        const v = this.view(k);
        if (v) v.dto = { ...v.dto, ...e.buffer };
        else this.bufs.push(this.newView(e.buffer));
        if (this.pendingSwitch === k) {
          this.pendingSwitch = null;
          void this.switchTo(k);
        }
        break;
      }
      case "buffer_updated": {
        const k = bufferKey(e.buffer.id);
        const v = this.view(k);
        if (!v) break; // unknown buffer: ignore
        // Marked unread here (its read position moved back): don't read it again on the spot.
        if (k === this.currentKey && e.buffer.read.seq < v.dto.read.seq) this.readHold = k;
        if (k === this.currentKey && this.readHold !== k && this.windowFocused && !this.dialog && (e.buffer.unread || e.buffer.mentions)) {
          // on screen: show it as read and tell core shortly (batched)
          v.dto = { ...e.buffer, unread: 0, mentions: 0, for_you: 0 };
          this.pendingRead = true;
          this.scheduleRead();
        } else {
          v.dto = { ...e.buffer };
        }
        break;
      }
      case "buffer_renamed":
        this.renameView(e.from, e.to);
        break;
      case "buffer_closed": {
        const k = bufferKey(e.buffer);
        this.bufs = this.bufs.filter((b) => bufferKey(b.dto.id) !== k);
        delete this.members[k];
        if (this.thread && bufferKey(this.thread.buffer) === k) this.thread = null;
        if (this.currentKey === k) {
          const nk = e.buffer.kind === "status" ? null : bufferKey({ kind: "network", network: e.buffer.network });
          const fallback = nk && this.view(nk) ? nk : this.order[0] ? bufferKey(this.order[0].dto.id) : "status";
          void this.switchTo(fallback);
        }
        break;
      }
      case "topic": {
        const v = this.view(bufferKey(e.buffer));
        if (v) v.dto = { ...v.dto, topic: e.topic };
        break;
      }
      case "members_changed":
        void this.onMembersChanged(e.buffer);
        break;
      case "network_joined": {
        void this.refreshNetworks();
        void this.refreshServers();
        void this.refreshPending();
        if (this.awaitingJoin) {
          this.awaitingJoin = false;
          this.goTo({ kind: "network", network: e.network.id });
          // Whichever sheet was waiting: ⌘J, or ⌘N with a device link pasted into it.
          if (this.dialog?.kind === "join_network" || this.dialog?.kind === "create_network") this.close();
          this.toast(`joined ${e.network.name}`);
        }
        break;
      }
      case "network_updated": {
        const i = this.networks.findIndex((n) => n.id === e.network.id);
        if (i >= 0) this.networks[i] = e.network;
        else this.networks.push(e.network);
        break;
      }
      case "network_left": {
        this.networks = this.networks.filter((n) => n.id !== e.network);
        if (this.currentKey !== "status" && !this.view(this.currentKey)) {
          void this.switchTo(this.order[0] ? bufferKey(this.order[0].dto.id) : "status");
        }
        break;
      }
      case "directory_changed":
        this.directoryRev++;
        break;
      case "server_status":
        this.setServerStatus(e.url, { reachable: e.reachable, last_ok_ms: e.last_ok_ms });
        break;
      case "connectivity":
        this.onConnectivity(e.server_url, e.online, e.queued);
        break;
      case "server_updated": {
        const i = this.servers.findIndex((s) => s.url === e.server.url);
        if (i >= 0) this.servers[i] = e.server;
        else this.servers = [...this.servers, e.server];
        break;
      }
      case "status":
        this.info(e.text, bufferKey(e.buffer));
        if (e.buffer.kind === "status") void this.refreshPending();
        break;
      case "error": {
        const info = errInfo(e.text);
        if (info.offline) {
          // Connectivity is the offline banner's job; keep the raw text for its Details.
          this.lastNetworkError = e.text;
          break;
        }
        const k = e.buffer ? bufferKey(e.buffer) : "status";
        const v = this.view(k) ?? this.view("status");
        // The same error on every poll pass is shown once, not as a wall of lines.
        if (v && v.banner === info.text) break;
        if (v) {
          v.banner = info.text;
          v.bannerDetail = info.detail;
        }
        this.info(`error: ${info.text}`, k);
        break;
      }
      case "resync":
      case "history_changed":
        void this.reload().then(() => this.reloadCurrent());
        break;
      case "history_transfer": {
        const t = e.transfer;
        const i = this.historyTransfers.findIndex((x) => x.network === t.network && x.fingerprint === t.fingerprint);
        if (i >= 0) this.historyTransfers[i] = t;
        else this.historyTransfers.push(t);
        break;
      }
      // SPEC §3.2: a device waits on one of my links for its code. The device link sheet
      // asks for it; elsewhere, say so (the network buffer has the notice too).
      case "device_link_request":
        this.linkRequestsRev++;
        if (this.dialog?.kind !== "device_link") {
          this.toast(`${e.request.name} asks to be added as you: if it is yours, type the code it shows`, 12_000, "/device confirm <code>");
        }
        break;
      // On the device being added: the code to type on the other device (in `pending` too).
      case "device_link_code":
        void this.refreshPending();
        break;
      // SPEC §3.3: first network without a recovery key: offer it once per launch.
      case "recovery_suggested":
        if (!this.recoverySuggested) {
          this.recoverySuggested = true;
          this.toast("No recovery key yet: set one up in Settings → Recovery. /recovery skip stops this.", 12_000, "/recovery setup");
        }
        break;
    }
  }

  /** Bumped by `device_link_request`: the device link sheet re-reads the waiting devices. */
  linkRequestsRev = $state(0);
  /** The recovery suggestion was shown this launch. */
  recoverySuggested = false;

  // ----- history for my other devices (SPEC §8.10, issue #1) -----

  /** Transfers still going out: the other device is waiting on this Mac. */
  get historyOwed(): HistoryTransferDto[] {
    return this.historyTransfers.filter((t) => t.state === "expected" || t.state === "pending" || t.state === "uploading");
  }

  /** ⌘Q, the window's close button and `/quit` come here: while history for a newly linked
   *  device is still going out, confirm first (the `quit` dialog); otherwise quit. */
  requestQuit(): void {
    if (this.historyOwed.length > 0) return this.open({ kind: "quit" });
    if (this.backend.kind === "tauri") void this.backend.quit();
    else this.info(`use ${keys("⌘Q")} to quit`);
  }

  /** A channel was renamed (core's BufferRenamed). A channel is its group, so the core keeps
   *  the buffer (`from` == `to.id`) and only the title changes. Moving a view to another id
   *  (lines, paging state, members, thread panel, selection, dialogs) is kept for safety. */
  private renameView(from: BufferRef, to: BufferDto): void {
    const fk = bufferKey(from);
    const tk = bufferKey(to.id);
    const v = this.view(fk);
    if (v && fk === tk) {
      v.dto = { ...to };
      return;
    }
    if (!v) {
      // Never saw the old one: treat it as an open.
      const t = this.view(tk);
      if (t) t.dto = { ...to };
      else this.bufs.push(this.newView({ ...to }));
      return;
    }
    // A stray view under the new name (a line that raced the rename) folds into this one.
    const stray = fk !== tk ? this.view(tk) : undefined;
    if (stray) this.bufs = this.bufs.filter((b) => b !== stray);
    const move = (l: UiLine): UiLine => ({ ...l, buffer: to.id });
    v.dto = { ...to };
    v.lines = v.lines.map(move);
    v.pending = v.pending.map(move);
    if (stray) {
      const merged = mergeLines(v.lines, stray.lines.map(move));
      v.lines = merged.lines;
      v.keys = merged.keys;
    }
    if (this.members[fk]) {
      this.members[tk] = this.members[fk]!;
      delete this.members[fk];
    }
    if (this.thread && bufferKey(this.thread.buffer) === fk) {
      this.thread = { ...this.thread, buffer: to.id, lines: this.thread.lines.map(move) };
    }
    if (this.pendingSwitch === fk) this.pendingSwitch = tk;
    // Mutate (not replace) so an open dialog about this channel stays mounted.
    if (this.dialog?.channel && bufferKey(this.dialog.channel) === fk) this.dialog.channel = to.id;
    if (this.currentKey === fk) {
      this.currentKey = tk;
      this.syncView();
    }
  }

  private async onMembersChanged(buffer: BufferRef) {
    const k = bufferKey(buffer);
    // My picture may have changed on another device of mine (core says so per buffer).
    if (buffer.kind === "network") void this.refreshMyAvatar();
    if (this.members[k] || k === this.currentKey) await this.refreshMembers(buffer);
    // a network-level change (nick, op) affects every buffer of that network
    if (buffer.kind === "network") {
      await this.refreshNetworks();
      const cur = this.current?.dto.id;
      if (cur && cur.kind !== "status" && cur.network === buffer.network && bufferKey(cur) !== k) await this.refreshMembers(cur);
    }
  }

  private ingestLine(line: UiLine) {
    const k = bufferKey(line.buffer);
    let v = this.view(k);
    if (!v) {
      v = this.newView({
        id: line.buffer,
        title: this.titleFor(line),
        topic: null,
        unread: 0,
        closed: false,
        invite_only: false,
        group: null,
        section: null,
        sort: 0,
        mentions: 0,
        last_activity_ms: line.ts_ms,
        for_you: 0,
        notify: "all",
        read: { seq: 0, at_ms: 0, prev_seq: 0, prev_at_ms: 0 },
      });
      this.bufs.push(v);
    }
    if (v.loaded) {
      if (!v.keys.has(line._k)) {
        v.lines.push(line);
        v.keys.add(line._k);
        capView(v);
      }
    } else if (v.loading) {
      // The first page is in flight and may or may not include this line: merge later.
      v.pending.push(line);
    }
    v.dto = { ...v.dto, last_activity_ms: line.ts_ms };
    if (line.mine && k === this.readHold) this.readHold = null; // sending reads it
    if (!line.mine && line.kind !== "notice") {
      if (k === this.currentKey && this.readHold !== k && this.windowFocused && !this.dialog) {
        this.pendingRead = true;
        this.scheduleRead();
      } else {
        // optimistic; the BufferUpdated that follows is authoritative
        const forYou = v.dto.notify !== "quiet" && line.mentions_me ? 1 : 0;
        v.dto = { ...v.dto, unread: v.dto.unread + 1, mentions: v.dto.mentions + (line.mentions_me ? 1 : 0), for_you: v.dto.for_you + forYou };
      }
    }
    const t = this.thread;
    const inOpenThread =
      !!t && sameBuffer(t.buffer, line.buffer) && !!line.reply_to && t.lines.some((l) => l.id === line.reply_to);
    if (inOpenThread && !t!.lines.some((l) => l._k === line._k)) t!.lines.push(line);
    if (line.reply_to && !line.mine && !inOpenThread && v.loaded) {
      const root = threadRoot(v.lines, line.reply_to);
      if (!this.threadNew.has(root)) this.threadNew = new Set(this.threadNew).add(root);
    }
  }

  private updateLine(line: UiLine) {
    const v = this.view(bufferKey(line.buffer));
    const replace = (arr: UiLine[]) => {
      const i = arr.findIndex((l) => l._k === line._k || (l.id !== null && l.id === line.id));
      if (i >= 0) arr[i] = { ...line, _k: arr[i]!._k };
    };
    if (v) replace(v.lines);
    if (this.thread && sameBuffer(this.thread.buffer, line.buffer)) replace(this.thread.lines);
  }

  /** A client-only info line (command output), like the TUI's `info`. */
  info(text: string, key: string = this.currentKey): void {
    const v = this.view(key) ?? this.view("status");
    if (!v) return;
    const lk = `local${++localCounter}`;
    v.keys.add(lk);
    v.lines.push({
      id: null,
      buffer: v.dto.id,
      from: null,
      nick: "--",
      ts_ms: Date.now(),
      kind: "notice",
      text,
      reply_to: null,
      reply_count: 0,
      edited: false,
      reactions: [],
      mine: false,
      mentions_me: false,
      seq: -1,
      state: "sent",
      failure: null,
      file: null,
      change: null,
      for_you: null,
      _k: lk,
      local: true,
    });
    capView(v);
  }

  // ----- updates -----

  /** A newer release was found; a later one than the dismissed one shows the banner again. */
  setUpdate(u: UpdateDto): void {
    if (this.update?.latest !== u.latest) this.updateDismissed = false;
    this.update = u;
    if (!this.latestRelease || isNewer(u.latest, this.latestRelease)) this.latestRelease = u.latest;
  }

  /** An update check finished (startup status, the periodic check, or Check now). */
  setUpdateCheck(c: UpdateCheckDto): void {
    if (c.latest) this.latestRelease = c.latest;
    if (c.update) this.setUpdate(c.update);
  }

  /** What a network's server is running, from its `/v2/info` (null until read, or when
   *  the server predates reporting it). */
  serverVersion(url: string | null | undefined): string | null {
    return this.servers.find((s) => s.url === url)?.version ?? null;
  }

  /** The release a server should move to, when the newest release is newer than what it
   *  runs; null when it's current or either version is unknown. */
  serverUpdate(url: string | null | undefined): string | null {
    const v = this.serverVersion(url);
    return v && isNewer(this.latestRelease, v) ? this.latestRelease : null;
  }

  /** rainshadow menu → Check for Updates…, Settings → Check now. */
  async checkForUpdates(): Promise<void> {
    try {
      const r = await this.backend.checkForUpdates();
      this.setUpdateCheck(r);
      if (r.update) {
        this.updateDismissed = false;
      } else {
        this.toast(r.latest ? `rainshadow ${r.current} is the latest version` : `no releases published yet (this is ${r.current})`);
      }
    } catch (e) {
      this.toast(`couldn't check for updates: ${errText(e)}`);
    }
  }

  /** Open the newer release's download page. */
  async openUpdate(): Promise<void> {
    try {
      await this.backend.openUpdate();
    } catch (e) {
      this.toast(errText(e));
    }
  }

  /** Short-lived notice. The same text never stacks: a repeat bumps the visible toast's
   *  count and keeps it up a little longer instead of adding another. */
  toast(text: string, ms: number = 2600, command?: string): void {
    const same = this.toasts.find((t) => t.text === text);
    if (same) {
      same.count = (same.count ?? 1) + 1;
      clearTimeout(this.toastTimers.get(same.id));
      this.toastTimers.set(same.id, setTimeout(() => this.dropToast(same.id), ms));
      return;
    }
    const id = ++this.toastSeq;
    this.toasts.push({ id, text, count: 1, command });
    this.toastTimers.set(id, setTimeout(() => this.dropToast(id), ms));
  }

  private dropToast(id: number) {
    this.toastTimers.delete(id);
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  // ----- connectivity -----

  /** Servers core currently can't reach (offline banner, sidebar dots). */
  get offlineServers(): string[] {
    return Object.entries(this.serverStatus)
      .filter(([, s]) => !s.reachable)
      .map(([u]) => u);
  }

  /** Is this network's server unreachable right now? */
  networkOffline(network: string | null | undefined): boolean {
    const url = this.net(network)?.server_url;
    return !!url && this.serverStatus[url]?.reachable === false;
  }

  /** Core's Connectivity event: online/offline and the queued count for one server. Retry
   *  timing isn't in the event, so ask `connectivity()` while offline. */
  onConnectivity(url: string, online: boolean, queued: number): void {
    this.queuedBy[url] = queued;
    this.queued = Object.values(this.queuedBy).reduce((a, b) => a + b, 0);
    this.setServerStatus(url, { reachable: online, last_ok_ms: this.serverStatus[url]?.last_ok_ms ?? null });
    if (!online) void this.refreshConnectivity();
  }

  /** Re-read retry timing and queued counts for every server. */
  async refreshConnectivity(): Promise<void> {
    try {
      const cs = await this.backend.connectivity();
      for (const c of cs) {
        this.queuedBy[c.url] = c.queued;
        this.setServerStatus(c.url, { reachable: c.online, last_ok_ms: c.last_ok_ms, next_retry_ms: c.next_retry_ms });
      }
      this.queued = Object.values(this.queuedBy).reduce((a, b) => a + b, 0);
    } catch {
      // startup error etc.
    }
  }

  setServerStatus(url: string, s: ServerStatus): void {
    const prev = this.serverStatus[url];
    this.serverStatus[url] = { ...prev, ...s };
    if (s.reachable) {
      if (prev && !prev.reachable && this.offlineServers.length === 0) {
        this.lastNetworkError = null;
        this.toast("Back online");
      }
    }
  }

  /** "Retry now" on the offline banner: poll immediately (core retries queued sends). */
  async retryNow(): Promise<void> {
    try {
      await this.backend.retryNow();
    } catch {
      // still offline: the banner stays
    }
    await this.refreshConnectivity();
  }

  /** Discard a queued or failed send for good (core removes it; `line_removed` follows). */
  async discardPending(line: UiLine): Promise<void> {
    if (!line.id) return;
    try {
      await this.backend.discardPending(line.id);
    } catch (e) {
      this.toast(errText(e));
    }
  }

  /** A failed send: back into core's outbox, same message and place (pending again). */
  async retryFailed(line: UiLine): Promise<void> {
    if (!line.id) return;
    try {
      await this.backend.retryPending(line.id);
      await this.backend.retryNow();
    } catch (e) {
      this.toast(errText(e));
    }
  }

  /** Drop a line from its view and the thread panel (core's `line_removed`). */
  private removeLine(buffer: BufferRef, id: string): void {
    const v = this.view(bufferKey(buffer));
    if (v) {
      const gone = v.lines.filter((l) => l.id === id);
      v.lines = v.lines.filter((l) => l.id !== id);
      for (const l of gone) v.keys.delete(l._k);
    }
    if (this.thread && bufferKey(this.thread.buffer) === bufferKey(buffer)) {
      this.thread.lines = this.thread.lines.filter((l) => l.id !== id);
    }
  }

  // ----- navigation -----

  async switchTo(key: string): Promise<void> {
    const v = this.view(key);
    if (!v) return;
    if (this.thread && bufferKey(this.thread.buffer) !== key) this.thread = null;
    const left = this.view(this.currentKey);
    if (left && left !== v) this.trimToNewest(left);
    this.shell.visited(this.currentKey, key);
    this.readHold = null;
    this.currentKey = key;
    v.dividerKey = null;
    const unread = v.dto.unread;
    this.syncView();
    if (!v.loaded) await this.load(v);
    if (this.currentKey !== key) return;
    v.dividerKey = unread > 0 ? this.firstUnreadKey(v, unread) : null;
    if (v.dto.id.kind !== "status") void this.refreshMembers(v.dto.id);
    await this.markRead(v);
  }

  /** Go to a buffer now if we have it, else as soon as its BufferOpened arrives. */
  goTo(b: BufferRef): void {
    const k = bufferKey(b);
    if (this.view(k)) void this.switchTo(k);
    else this.pendingSwitch = k;
  }

  private firstUnreadKey(v: BufView, unread: number): string | null {
    let n = 0;
    for (let i = v.lines.length - 1; i >= 0; i--) {
      const l = v.lines[i]!;
      if (!l.mine && l.kind !== "notice" && !l.local) {
        n++;
        if (n >= unread) return l._k;
      }
    }
    return v.lines[0]?._k ?? null;
  }

  async markRead(v: BufView): Promise<void> {
    if (v.dto.unread || v.dto.mentions || v.dto.for_you) v.dto = { ...v.dto, unread: 0, mentions: 0, for_you: 0 };
    try {
      await this.backend.markRead(v.dto.id);
    } catch {
      // status buffer etc.
    }
  }

  private scheduleRead() {
    if (this.readTimer) return;
    this.readTimer = setTimeout(() => {
      this.readTimer = null;
      const v = this.current;
      if (v && this.pendingRead && this.readHold !== this.currentKey) {
        this.pendingRead = false;
        void this.markRead(v);
      }
    }, 150);
  }

  step(delta: number): void {
    const o = this.order;
    if (o.length === 0) return;
    const i = o.findIndex((b) => bufferKey(b.dto.id) === this.currentKey);
    const n = o[(i + delta + o.length) % o.length]!;
    void this.switchTo(bufferKey(n.dto.id));
  }

  /** ⌥↑ / ⌥↓: next buffer with unread. */
  nextUnread(delta: number): void {
    const o = this.order;
    const i = o.findIndex((b) => bufferKey(b.dto.id) === this.currentKey);
    for (let s = 1; s <= o.length; s++) {
      const b = o[(((i + delta * s) % o.length) + o.length) % o.length]!;
      if (b.dto.unread > 0 || b.dto.mentions > 0) {
        void this.switchTo(bufferKey(b.dto.id));
        return;
      }
    }
  }

  setWindowFocused(f: boolean): void {
    this.windowFocused = f;
    const v = this.current;
    if (f && v && !this.dialog && this.readHold !== this.currentKey && (v.dto.unread || v.dto.mentions)) void this.markRead(v);
  }

  /** "Mark unread" on the buffer on screen: keep it unread until the user scrolls, switches
   *  buffer or sends (`releaseRead`). Detected from the read position moving back, so every
   *  caller (line action, /unread) gets it. */
  readHold = $state<string | null>(null);

  async markUnread(buffer: BufferRef, from: string): Promise<void> {
    this.readHold = bufferKey(buffer);
    await this.backend.markUnread(buffer, from);
  }

  /** The reader moved on (scrolled the list): reading on screen resumes. */
  releaseRead(): void {
    this.readHold = null;
  }

  /** Tell the native side what's on screen: the current buffer, or null under a dialog. */
  syncView(): void {
    const showing = this.dialog ? null : (this.current?.dto.id ?? null);
    void this.backend.setViewState(showing).catch(() => {});
  }

  // ----- history -----

  /** A view we left keeps only its newest page; scrolling up re-pages the rest. */
  private trimToNewest(v: BufView): void {
    if (v.loaded && v.lines.length > PAGE) capView(v, PAGE);
  }

  private async load(v: BufView): Promise<void> {
    v.loading = true;
    v.pending = [];
    try {
      const page = await this.backend.historyBefore(v.dto.id, null, PAGE);
      const local = v.lines.filter((l) => l.local);
      const merged = mergeLines(
        page.lines.map((l) => keyed(l)),
        [...v.pending, ...local],
      );
      v.lines = merged.lines;
      v.keys = merged.keys;
      v.before = page.before;
      v.hasOlder = page.before !== null;
      v.loaded = true;
    } catch (e) {
      v.banner = errText(e);
      v.bannerDetail = errDetail(e);
      v.loaded = true;
    } finally {
      v.pending = [];
      v.loading = false;
    }
  }

  /** Prepend the next older page. Returns how many lines were added. */
  async loadOlder(v: BufView): Promise<number> {
    if (!v.hasOlder || v.loading) return 0;
    v.loading = true;
    try {
      const page = await this.backend.historyBefore(v.dto.id, v.before, PAGE);
      const older = page.lines.map((l) => keyed(l)).filter((l) => !v.keys.has(l._k));
      for (const l of older) v.keys.add(l._k);
      v.lines = [...older, ...v.lines];
      v.before = page.before;
      v.hasOlder = page.before !== null;
      return older.length;
    } catch (e) {
      v.banner = errText(e);
      v.bannerDetail = errDetail(e);
      return 0;
    } finally {
      v.loading = false;
    }
  }

  async reloadCurrent(): Promise<void> {
    const v = this.current;
    if (!v) return;
    v.loaded = false;
    await this.load(v);
  }

  // ----- conversation (REDESIGN §3; fe-conversation) -----

  /** Keyboard select mode (keys P3): the selected line, for the composer's mode line. */
  selection = $state<{ key: string; line: UiLine } | null>(null);
  /** ⌥↑ / ⌥↓ from anywhere: the message list consumes it and selects a line. */
  selectRequest = $state<{ dir: -1 | 1; n: number } | null>(null);
  /** Thread summaries (C15) by `<bufferKey>|<root>`: repliers, last reply, new replies, following. */
  threadInfo = $state<Record<string, ThreadSummaryDto>>({});

  /** Bots' activity lines (SPEC §8.13) by `<bufferKey>|<member>`. Memory only. */
  activity = $state<ActivityMap>({});

  private onConversationEvent(e: EventDto): void {
    if (e.type === "thread_updated") this.threadInfo[`${bufferKey(e.thread.buffer)}|${e.thread.root}`] = e.thread;
    else if (e.type === "seam_updated") this.updateLine(keyed({ ...e.line }));
    else if (e.type === "activity") applyActivity(this.activity, e.activity);
    else if (e.type === "buffer_closed") dropBuffer(this.activity, e.buffer);
    // Events were lost: a clear may be among them.
    else if (e.type === "resync") this.activity = {};
  }

  /** Where the message list of `buffer`, showing the messages `shown`, puts its bots at work;
   *  nothing with "Show bot activity" off. */
  activityIn(buffer: BufferRef, shown: Iterable<ShownLine>): ActivityPlacement {
    if (this.settings.show_bot_activity === false) return { inline: new Map(), bottom: [] };
    return placeActivity(this.activity, buffer, shown);
  }

  /** What the bottom of thread `root` shows of bots at work in it; nothing with the setting off. */
  activityInThread(buffer: BufferRef, root: string): string[] {
    if (this.settings.show_bot_activity === false) return [];
    return threadActivity(this.activity, buffer, root);
  }

  /** A buffer's thread summaries (the message list loads them when it opens). */
  async loadThreads(buffer: BufferRef): Promise<void> {
    if (buffer.kind === "status" || buffer.kind === "network") return;
    try {
      for (const t of await this.backend.threadSummaries(buffer)) this.threadInfo[`${bufferKey(t.buffer)}|${t.root}`] = t;
    } catch {
      // the hint falls back to loaded lines
    }
  }

  /** `/why <msgid>`: the message list opens that line's path popover (or prints it). */
  pathRequest = $state<{ key: string; id: string; n: number } | null>(null);

  requestPath(buffer: BufferRef, id: string): void {
    this.pathRequest = { key: bufferKey(buffer), id, n: (this.pathRequest?.n ?? 0) + 1 };
  }

  threadOf(buffer: BufferRef, root: string): ThreadSummaryDto | undefined {
    return this.threadInfo[`${bufferKey(buffer)}|${root}`];
  }

  /** ⌥↑ selects the newest line (⌥↓ the oldest loaded), in the current buffer. */
  requestSelect(dir: -1 | 1 = -1): void {
    this.selectRequest = { dir, n: (this.selectRequest?.n ?? 0) + 1 };
  }

  /** Letter or Log for a buffer: its override, else the global setting (calm P2). */
  densityOf(key: string = this.currentKey): "letter" | "log" {
    const s = this.settings as Partial<SettingsDto> & { density_overrides?: Record<string, "letter" | "log"> };
    return s.density_overrides?.[key] ?? s.density ?? "letter";
  }

  /** Set the layout globally (key omitted) or for one buffer (null clears the override). */
  setDensity(d: "letter" | "log" | null, key?: string): void {
    if (key === undefined) {
      if (d) void this.updateSettings({ density: d });
      return;
    }
    const o = { ...(this.settings.density_overrides ?? {}) };
    if (d) o[key] = d;
    else delete o[key];
    void this.updateSettings({ density_overrides: o });
  }

  /** ⌘⇧D: flip the global layout (a buffer with an override keeps it). */
  toggleDensity(): void {
    const next = (this.settings.density ?? "letter") === "letter" ? "log" : "letter";
    this.setDensity(next);
    this.toast(next === "log" ? "Log: one line per message" : "Letter: runs under one name");
  }

  isFollowing(buffer: BufferRef, root: string): boolean {
    return this.threadOf(buffer, root)?.following ?? false;
  }

  /** Follow or unfollow a thread (nav P4, C15; the core auto-follows when you start or reply). */
  async setFollowing(buffer: BufferRef, root: string, on: boolean): Promise<void> {
    const k = `${bufferKey(buffer)}|${root}`;
    const cur = this.threadInfo[k];
    if (cur) this.threadInfo[k] = { ...cur, following: on };
    try {
      this.threadInfo[k] = on ? await this.backend.followThread(buffer, root) : await this.backend.unfollowThread(buffer, root);
    } catch (e) {
      if (cur) this.threadInfo[k] = cur;
      this.toast(errText(e));
    }
  }

  // ----- threads -----

  async openThread(buffer: BufferRef, root: string): Promise<void> {
    if (this.threadNew.has(root)) {
      const n = new Set(this.threadNew);
      n.delete(root);
      this.threadNew = n;
    }
    // C15: its new replies are seen now (For you and Catch-up drop it).
    void this.backend.markThreadRead(buffer, root).catch(() => {});
    this.thread = { buffer, root, lines: [], loading: true };
    try {
      const ls = await this.backend.thread(buffer, root);
      if (this.thread?.root === root) this.thread.lines = ls.map((l) => keyed(l));
    } catch (e) {
      this.toast(errText(e));
      this.thread = null;
      return;
    } finally {
      if (this.thread?.root === root) this.thread.loading = false;
    }
  }

  closeThread(): void {
    this.thread = null;
  }

  // ----- composer -----

  requestComposer(req: { text?: string; edit?: { id: string; text: string }; pick?: boolean }): void {
    this.composerRequest = { ...req, n: (this.composerRequest?.n ?? 0) + 1 };
  }

  // ----- avatars (SPEC §8.14) -----

  async refreshMyAvatar(): Promise<void> {
    try {
      this.myAvatar = await this.backend.myAvatar();
    } catch {
      // no core yet (startup failed, locked): keep what we had
    }
  }

  /** Set my picture on every network from a picked file's bytes. Rejects with the core's error. */
  async setAvatar(bytes: Uint8Array): Promise<void> {
    await this.backend.setAvatar(bytes);
    await this.refreshMyAvatar();
  }

  /** Back to the default picture on every network. Rejects with the core's error. */
  async clearAvatar(): Promise<void> {
    await this.backend.clearAvatar();
    await this.refreshMyAvatar();
  }

  // ----- files -----

  /** Blob URL of an inline image (downloads it once; the core keeps it locally after). */
  previewUrl(buffer: BufferRef, id: string): Promise<string> {
    let p = this.previews.get(id);
    if (!p) {
      p = this.backend.filePreview(buffer, id).then((bytes) => URL.createObjectURL(new Blob([bytes])));
      // A failure (offline, expired) may pass: let the next render try again.
      p.catch(() => this.previews.delete(id));
      this.previews.set(id, p);
    }
    return p;
  }

  /** Save a shared file to Downloads; resolves to the path (toasts the error and rethrows). */
  async saveFile(buffer: BufferRef, id: string): Promise<string> {
    try {
      const path = await this.backend.saveFile(buffer, id);
      this.savedFiles[id] = path;
      this.toast(`saved to ${path.replace(/^\/Users\/[^/]+/, "~")}`);
      return path;
    } catch (e) {
      this.toast(errText(e));
      throw e;
    }
  }

  /** Open a shared file with its default app: saves it to Downloads first (once), then opens
   *  that copy. Apps and scripts are refused by the bridge (toasted). */
  async openFile(buffer: BufferRef, id: string): Promise<void> {
    const path = this.savedFiles[id] ?? (await this.saveFile(buffer, id));
    try {
      await this.backend.openFile(path);
    } catch (e) {
      this.toast(errText(e));
      throw e;
    }
  }

  /** Open a link from a message in the browser (a click on it, or `o` on a selected line
   *  without a file). Only http(s); the bridge refuses the rest (toasted). */
  async openLink(url: string): Promise<void> {
    try {
      await this.backend.openLink(url);
    } catch (e) {
      this.toast(errText(e));
    }
  }

  /** My last editable line in a buffer (↑ in an empty composer). */
  lastMine(key: string = this.currentKey): UiLine | undefined {
    const v = this.view(key);
    if (!v) return undefined;
    for (let i = v.lines.length - 1; i >= 0; i--) {
      const l = v.lines[i]!;
      if (l.mine && l.id && l.kind !== "notice") return l;
    }
    return undefined;
  }

  // ----- dialogs -----

  open(d: DialogState): void {
    this.dialog = d;
    this.syncView();
  }

  /** Set by a dialog that may need to ask before closing (the device link sheet while history
   *  is still going out). Return false to keep the dialog open; it shows its own question. */
  closeGuard: (() => boolean) | null = null;

  /** Esc from anywhere: the open dialog's guard first, then close. */
  requestClose(): void {
    if (this.closeGuard && !this.closeGuard()) return;
    this.close();
  }

  close(): void {
    this.closeGuard = null;
    this.dialog = null;
    this.syncView();
    const v = this.current;
    if (v && this.windowFocused && this.readHold !== this.currentKey && (v.dto.unread || v.dto.mentions)) void this.markRead(v);
  }

  // ----- settings -----

  async updateSettings(patch: Partial<SettingsDto>): Promise<void> {
    const next = { ...this.settings, ...patch };
    this.settings = next; // optimistic
    applySettings(next);
    try {
      this.settings = await this.backend.setSettings(next);
      applySettings(this.settings);
      this.pollMs = this.settings.poll_ms;
    } catch (e) {
      this.toast(errText(e));
    }
  }

  /** Text size one step up (1), down (-1) or back to 100% (0): View › Zoom, ⌘= / ⌘-. */
  zoom(dir: 1 | -1 | 0): void {
    const ui_scale = zoomStep(this.settings.ui_scale, dir);
    if (ui_scale !== this.settings.ui_scale) void this.updateSettings({ ui_scale });
  }

  // ----- helpers for components -----

  channelsOf(network: string): BufView[] {
    return this.bufs.filter((b) => b.dto.id.kind === "channel" && b.dto.id.network === network);
  }

  isOp(network: string | null | undefined): boolean {
    return this.net(network)?.i_am_op ?? false;
  }

  /** Is this sidebar group folded? (`ChannelGroup.key`) */
  groupCollapsed(key: string | null): boolean {
    return !!key && this.settings.collapsed_groups.includes(key);
  }

  toggleGroup(key: string): void {
    const cur = this.settings.collapsed_groups;
    void this.updateSettings({
      collapsed_groups: cur.includes(key) ? cur.filter((k) => k !== key) : [...cur, key],
    });
  }
}

/** The top of a reply chain: follow reply_to through the loaded lines. */
export function threadRoot(lines: UiLine[], id: string): string {
  const byId = new Map(lines.filter((l) => l.id).map((l) => [l.id!, l]));
  let cur = id;
  for (let i = 0; i < 64; i++) {
    const p = byId.get(cur)?.reply_to;
    if (!p) break;
    cur = p;
  }
  return cur;
}
