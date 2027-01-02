// In-browser fake rainshadow for `pnpm dev` and Playwright tests (no server, no crypto).
// Same canned world as the TUI's FakeBackend (crates/rainshadow-tui/src/fake.rs): you are
// "tahlequah" on two networks; bots answer your messages (threaded if they end in "?").
//
// Fidelity rules (match the real bridge / core):
// * BufferOpened before a switch; local echo as a Line event; LineUpdated on the parent
//   (and ancestors) when reply_count changes.
// * BufferUpdated after every Line and Topic, and after every mark_read / mark_unread.
// * leave_network: BufferClosed for each of its buffers, then a status line, then NetworkLeft.
// * mentions_me: whole word, case-insensitive; every incoming query line counts.
// * seq: per-buffer position (0 = oldest); history_before's `before` is exclusive.
// * kick: ops / channel creator only; shows as a /me from the kicker.
// * Listed channels' creator or a network op may rename them (same buffer, new title; a
//   BufferRenamed with from == to.id), make them invite-only (/join refused) or file them
//   under a group; closed channels can't be changed. A notice in the channel, then
//   DirectoryChanged.
// * ServerStatus only on change (servers start assumed reachable).
// * Servers are implicit (v3): a creation link (single-use ticket) or an invite link names
//   the server. Invite links carry no token. A reused ticket fails like core's BadTicket.
// * /network kick: ops only; removes the member from the network and its channels, drops a
//   query with them, starts a new generation (dev info shows it), reason as chat after.
// * Channels are groups (random 16-byte IDs), not names: several may share a name, and
//   closed ones are titled `#name~tag` exactly as the core does (lib/chantag.ts).
// * startup_error (data dir locked): every core call fails with kind "startup" until
//   retry_startup succeeds.
// * `?encrypted`: app_info.locked until unlock(MOCK_PASSCODE); core calls fail with kind
//   "encrypted" meanwhile. `?touchid` makes Touch ID unlock available.
// * `?setup`: a new data dir: app_info.needs_setup until setup_encryption (encrypted) or
//   skip_encryption (plaintext); core calls fail with kind "setup" meanwhile.
// The slash-command parser here approximates rainshadow-commands; the real one runs in Rust.

import { fileManager } from "../platform";
import type { Backend, Unsubscribe } from "./backend";
import { bufferKey, MAX_FILE_SIZE } from "./backend";
import * as chantag from "../chantag";
import { commandEffect } from "../effects";
import { mediaKind, mimeFor, openableName, sniffAudio, sniffImage, sniffPdf } from "../files";
import { FIN_PNG, KELP_SURVEY_PDF, MOON_PNG, toneWav } from "./fixtures";
import type {
  AppEventDto,
  AppInfoDto,
  BufferCatchUpDto,
  BufferDto,
  BufferRef,
  ChannelDto,
  CatchUpDto,
  ChatLineDto,
  ComparedDto,
  ComparedMarkDto,
  Command,
  CommandEffectDto,
  ConnectivityDto,
  DevMailboxDto,
  DevNetworkDto,
  DeviceDto,
  DeviceLinkRequestDto,
  HistoryTransferDto,
  EncryptionDto,
  ErrorDto,
  EventDto,
  FileDto,
  HistoryPageDto,
  HookDto,
  InviteDto,
  KeyStatusDto,
  LineKindDto,
  MemberDto,
  MessagePathDto,
  NetworkDto,
  NotifyLevelDto,
  PendingDto,
  PendingJoinDto,
  RecoveryStatusDto,
  ServerDto,
  SettingsDto,
  ThreadSummaryDto,
  UpdateCheckDto,
  UpdateDto,
} from "./bindings";

const SERVER = "http://127.0.0.1:7878";
const SERVER_HOST = "127.0.0.1:7878";
/** Mock reconnect backoff while offline (core probes on its own schedule). */
const RETRY_MS = 8000;
const BOT_LINES = [
  "click.",
  "whistle.",
  "noted, swimming it over",
  "the pod says: lgtm",
  "the mailbox rotated; read you on the next epoch",
];

export const LOCKED_MESSAGE =
  "~/Library/Application Support/rainshadow is already open in another rainshadow client (pid 4242); quit it or use a different data dir";

export const DEFAULT_SETTINGS: SettingsDto = {
  theme: "system",
  font_size: 13,
  message_font: "system",
  custom_font: "",
  ui_scale: 100,
  notifications: true,
  notification_detail: "name_only",
  nick_width: 10,
  sidebar_width: 248,
  thread_width: 468,
  show_msgids: false,
  nicklist_visible: true,
  threads_inline: false,
  poll_ms: 2000,
  collapsed_groups: [],
  dev_mode: false,
  density: "letter",
  density_overrides: {},
  catch_up_on_launch: "when_for_you",
  who_can_read_visible: false,
  network_colours: {},
  check_updates: true,
  show_bot_activity: true,
};

const SETTINGS_KEY = "rainshadow.mock.settings.v1";

function err(kind: string, message: string): ErrorDto {
  return { kind, message };
}

/** Round-robin counter for picking bots and canned replies. */
let seq = 0;
function rand(n: number): Uint8Array {
  return crypto.getRandomValues(new Uint8Array(n));
}
function hex(n: number): string {
  seq++;
  return [...rand(n)].map((b) => (b & 15).toString(16)).join("");
}
function fp(): string {
  return hex(32).match(/.{4}/g)!.join(" ");
}
/** Grouped hex fingerprint <-> the base64url `fp=` of an invite link (16 bytes). */
function fpToB64(fingerprint: string): string {
  const bytes = fingerprint.replace(/\s+/g, "").match(/../g)!.map((h) => parseInt(h, 16));
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
/** The grouped-hex fingerprint an invite link's `fp=` names (stable for the same link). */
export function fpFromLink(link: string): string {
  const b = /[?&]fp=([A-Za-z0-9_-]+)/.exec(link)?.[1] ?? "";
  const abc = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  let bits = "";
  for (const c of b) bits += Math.max(0, abc.indexOf(c)).toString(2).padStart(6, "0");
  let h = "";
  for (let i = 0; i + 4 <= bits.length && h.length < 32; i += 4) h += parseInt(bits.slice(i, i + 4), 2).toString(16);
  return h.padEnd(32, "0").match(/.{4}/g)!.join(" ");
}

/** base64url string of `n` chars (fake invite secrets / fingerprints). */
function b64(n: number): string {
  const abc = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  seq++;
  return [...rand(n)].map((b) => abc[b & 63]).join("");
}

function mentionRe(nick: string): RegExp {
  const e = nick.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(^|[^\\p{L}\\p{N}_\\-\\[\\]\\\\\`^{}|~])${e}($|[^\\p{L}\\p{N}_\\-\\[\\]\\\\\`^{}|~])`, "iu");
}

/** A channel of the mock world: identified by its group ID (32 hex), never by its name. */
interface MockChan {
  gid: string;
  name: string;
  topic: string;
  closed: boolean;
  joined: boolean;
  member_count: number | null;
  i_created: boolean;
  invite_only: boolean;
  /** Who is in it, by member id, when known exactly (else the first `member_count`). */
  members?: string[];
  /** Sidebar group (listed channels). */
  group: string | null;
  /** Webhooks (SPEC §8.12); `link` only on the device that made one. */
  hooks?: HookDto[];
}

/** A channel with defaults (listed, not joined, ungrouped, a random group ID). */
function mockChan(name: string, topic: string, o: Partial<MockChan> = {}): MockChan {
  return {
    gid: hex(32),
    name,
    topic,
    closed: false,
    joined: false,
    member_count: null,
    i_created: false,
    invite_only: false,
    group: null,
    ...o,
  };
}

interface Net {
  dto: NetworkDto;
  members: MemberDto[];
  channels: MockChan[];
  /** My own sections (SPEC §8.10): names in order, each with channel buffer keys in order;
   *  null = none yet (the shared groups). */
  layout: Array<{ name: string; channels: string[] }> | null;
  invites: Array<InviteDto & { link: string; note?: string | null }>;
  /** Dev mode (SPEC §10.1): network key generation and the network group's epoch. */
  generation: number;
  epoch: number;
}

export interface MockOptions {
  /** Delay before bots answer (ms). Tests set 0. */
  botDelayMs?: number;
  /** Start with no servers or networks (first-run flow). */
  empty?: boolean;
  /** Delay before an inviter admits a join (ms). Defaults to botDelayMs. */
  joinDelayMs?: number;
  /** Simulate the data dir being open in another client (startup_error until retry). */
  locked?: boolean;
  /** Report the server as unreachable. */
  offline?: boolean;
  /** Persist settings in localStorage (dev); tests keep them in memory. */
  persistSettings?: boolean;
  /** Start with an encrypted data dir (unlock screen; passcode [`MOCK_PASSCODE`]). */
  encrypted?: boolean;
  /** Open Catch-up on launch when something is for you (the app's default). Tests and
   *  `?fresh` start in the first channel instead unless this is set (`?catchup`). */
  catchUp?: boolean;
  /** Touch ID unlock is available (and, with `encrypted`, already set up). */
  touchId?: boolean;
  /** A newer release is out (`?update`): the update banner shows at launch. */
  update?: boolean;
  /** A new data dir: the setup screen (encrypt, or continue without) comes first. */
  needsSetup?: boolean;
  /** What `app_info.os` says (`?os=windows`); macOS unless set, whatever the host, so tests
   *  see one set of strings. */
  os?: string;
}

/** The mock build's version. */
const MOCK_VERSION = "0.0.1";

/** The mock's passcode for `?encrypted`. */
export const MOCK_PASSCODE = "correct horse battery";
const MIN_PASSCODE = 8;

/** Calls that work while startup failed (they don't need the core). */
const NO_CORE = new Set([
  "appInfo",
  "retryStartup",
  "unlock",
  "unlockTouchId",
  "setupEncryption",
  "skipEncryption",
  "revealDataDir",
  "updateStatus",
  "checkForUpdates",
  "openUpdate",
  "openLink",
  "mockUpdate",
  "useDataDir",
  "onEvent",
  "onAppEvent",
  "parseCommand",
  "commandHelp",
  "commandEffect",
  "getSettings",
  "setSettings",
  "setViewState",
  "emitApp",
  "setReachable",
  "failPending",
]);

export class MockBackend implements Backend {
  readonly kind = "mock" as const;
  private listeners = new Set<(e: EventDto) => void>();
  private appListeners = new Set<(e: AppEventDto) => void>();
  private servers_: ServerDto[] = [];
  private nets = new Map<string, Net>();
  private bufs = new Map<string, BufferDto>();
  private lines = new Map<string, ChatLineDto[]>();
  /** Avatar pictures by content ID (SPEC §8.14); my own ID is `myAvatar_`. */
  private avatars = new Map<string, Uint8Array>();
  private myAvatar_: string | null = null;
  private pending: PendingJoinDto[] = [];
  private usedLinks = new Map<string, string>();
  /** Creation tickets already spent (single-use, like the server's). */
  private usedTickets = new Set<string>();
  /** Stable fake IDs for dev mode, by what they name. */
  private devIds = new Map<string, string>();
  private botDelay: number;
  private joinDelay: number;
  private settings: SettingsDto;
  private persist: boolean;
  private now = Date.now() - 3_600_000;
  private startupError: string | null;
  /** Encryption at rest: the passcode (null = plaintext), locked until unlocked. */
  private passcode: string | null;
  private dirLocked: boolean;
  /** New data dir waiting for the setup screen. */
  private needsSetup: boolean;
  private touchIdAvailable: boolean;
  private touchId: boolean;
  private os: string;
  /** Offline simulation: sends queue here until the server is reachable again. */
  private online = true;
  private offlineSince = Date.now();
  private nextRetry: number | null = null;
  private queue: PendingDto[] = [];
  /** "Retry now" brings the server back (dev control and tests flip it). */
  reachableOnRetry = false;
  /** Last buffer the UI said it's showing (tests read it). */
  viewing: BufferRef | null = null;

  constructor(opts: MockOptions = {}) {
    this.botDelay = opts.botDelayMs ?? 700;
    this.joinDelay = opts.joinDelayMs ?? this.botDelay;
    this.persist = opts.persistSettings ?? false;
    this.settings = this.loadSettings();
    if (!this.persist && !opts.catchUp) this.settings.catch_up_on_launch = "never";
    this.startupError = opts.locked ? LOCKED_MESSAGE : null;
    this.passcode = opts.encrypted ? MOCK_PASSCODE : null;
    this.dirLocked = !!opts.encrypted;
    this.needsSetup = !!opts.needsSetup && !opts.encrypted;
    this.touchIdAvailable = !!opts.touchId;
    this.touchId = !!opts.encrypted && !!opts.touchId;
    this.os = opts.os ?? "macos";
    this.updateOut = !!opts.update;
    this.openBuffer({ kind: "status" }, "status", null, false);
    if (!opts.empty) this.seed();
    if (opts.offline) {
      this.online = false;
      // out of reach since before launch (the weather banner shows at once, REDESIGN §8)
      this.offlineSince = Date.now() - 10 * 60_000;
      this.nextRetry = Date.now() + RETRY_MS;
      setTimeout(() => {
        if (this.servers_.length > 0) {
          this.emit({ type: "server_status", url: SERVER, reachable: false, last_ok_ms: null });
          this.emitConnectivity();
        }
      }, 0);
    }
    // While startup failed, every core call rejects with kind "startup"; while the data
    // dir is encrypted and locked, with kind "encrypted".
    return new Proxy(this, {
      get(t, p, r) {
        const v = Reflect.get(t, p, r);
        if (typeof v === "function" && typeof p === "string" && !NO_CORE.has(p) && p !== "constructor") {
          if (t.startupError)
            return async () => {
              throw err("startup", t.startupError!);
            };
          if (t.dirLocked)
            return async () => {
              throw err("encrypted", "unlock rainshadow first");
            };
          if (t.needsSetup)
            return async () => {
              throw err("setup", "set up rainshadow first");
            };
        }
        return v;
      },
    });
  }

  // ----- events -----

  async onEvent(handler: (e: EventDto) => void): Promise<Unsubscribe> {
    this.listeners.add(handler);
    return () => this.listeners.delete(handler);
  }

  async onAppEvent(handler: (e: AppEventDto) => void): Promise<Unsubscribe> {
    this.appListeners.add(handler);
    return () => this.appListeners.delete(handler);
  }

  private emit(e: EventDto) {
    for (const l of this.listeners) l(e);
    // Like the core: a channel that came, went, was renamed or regrouped can move the others.
    const net =
      e.type === "buffer_opened" || e.type === "buffer_renamed"
        ? (e.type === "buffer_opened" ? e.buffer : e.to).id
        : e.type === "buffer_closed"
          ? e.buffer
          : null;
    if (net && net.kind === "channel") this.relayout(net.network);
    else if (e.type === "directory_changed") this.relayout(e.network);
  }

  // ----- my sidebar layout (SPEC §8.10) -----

  /** A network's channels in my layout: my sections first (unplaced channels join the one
   *  named like their shared group), then the shared groups; unnamed first, A–Z among the
   *  unplaced, no empty sections. */
  private sections(network: string): Array<{ name: string; channels: BufferDto[] }> {
    const chans = [...this.bufs.values()].filter((b) => b.id.kind === "channel" && b.id.network === network);
    const out: Array<{ name: string; channels: BufferDto[] }> = [];
    const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
    const placed = new Set<string>();
    for (const s of this.nets.get(network)?.layout ?? []) {
      const cs = s.channels.flatMap((k) => {
        const b = this.bufs.get(k);
        if (!b || !chans.includes(b) || placed.has(k)) return [];
        placed.add(k);
        return [b];
      });
      const at = out.find((x) => same(x.name, s.name));
      if (at) at.channels.push(...cs);
      else out.push({ name: s.name, channels: cs });
    }
    const rest = chans
      .filter((b) => !placed.has(bufferKey(b.id)))
      .sort((a, b) => (a.group ?? "").toLowerCase().localeCompare((b.group ?? "").toLowerCase()) || a.title.localeCompare(b.title));
    for (const b of rest) {
      const at = out.find((x) => same(x.name, b.group ?? ""));
      if (at) at.channels.push(b);
      else out.push({ name: b.group ?? "", channels: [b] });
    }
    const kept = out.filter((s) => s.channels.length > 0);
    const top = kept.findIndex((s) => s.name === "");
    if (top > 0) kept.unshift(...kept.splice(top, 1));
    return kept;
  }

  /** Give each channel its section and place; say each one that moved. */
  private relayout(network: string) {
    let i = 0;
    for (const s of this.sections(network)) {
      for (const b of s.channels) {
        const section = s.name || null;
        if (b.section !== section || b.sort !== i) {
          b.section = section;
          b.sort = i;
          this.bufferUpdated(b);
        }
        i++;
      }
    }
  }

  private storeSections(network: string, sections: Array<{ name: string; channels: BufferDto[] }>) {
    this.net(network).layout = sections.map((s) => ({ name: s.name, channels: s.channels.map((b) => bufferKey(b.id)) }));
    this.relayout(network);
  }

  private sectionName(name: string): string {
    const n = name.trim();
    if (new TextEncoder().encode(n).length > 64) throw err("invalid", "invalid input: a section name is at most 64 bytes");
    return n;
  }

  /** Test hook: send a native UI event (menu action, notification click). */
  emitApp(e: AppEventDto) {
    for (const l of this.appListeners) l(e);
  }

  /** Test/dev hook: flip the server's reachability. Coming back flushes the outbox. */
  setReachable(reachable: boolean) {
    if (reachable === this.online) return;
    this.online = reachable;
    this.offlineSince = Date.now();
    this.nextRetry = reachable ? null : Date.now() + RETRY_MS;
    this.emit({ type: "server_status", url: SERVER, reachable, last_ok_ms: reachable ? Date.now() : Date.now() - 60_000 });
    if (reachable) this.flush();
    this.emitConnectivity();
  }

  /** Test hook: give up on a queued message (core's Failed state). */
  failPending(id: string, reason: string) {
    const i = this.queue.findIndex((q) => q.id === id);
    if (i < 0) return;
    const [q] = this.queue.splice(i, 1);
    this.setState(q!.buffer, id, "failed", reason);
    this.emitConnectivity();
  }

  get isOnline(): boolean {
    return this.online;
  }

  private emitConnectivity() {
    this.emit({ type: "connectivity", server_url: SERVER, online: this.online, since_ms: this.offlineSince, queued: this.queue.length });
  }

  private setState(buffer: BufferRef, id: string, state: "sent" | "pending" | "failed", failure: string | null) {
    const l = this.lines.get(bufferKey(buffer))?.find((x) => x.id === id);
    if (!l) return;
    l.state = state;
    l.failure = failure;
    this.emit({ type: "line_updated", line: { ...l } });
  }

  /** Deliver everything queued, FIFO (core flushes per buffer in order). */
  private flush() {
    const q = this.queue;
    this.queue = [];
    for (const p of q) this.setState(p.buffer, p.id, "sent", null);
  }

  /** Server-bound actions fail fast while offline (core's ClientError::Offline). */
  private needOnline(what: string) {
    if (!this.online) throw err("offline", `${SERVER_HOST} is offline; ${what} needs the server, try again when it's back`);
  }

  // ----- world building -----

  private member(nick: string, op: boolean, isMe: boolean): MemberDto {
    return { id: `m-${nick}-${hex(6)}`, nick, op, fingerprint: fp(), is_me: isMe, compared: { state: "never" }, bot: null, avatar: isMe ? this.myAvatar_ : null };
  }

  /** Keep a picture and return its content ID (the core hashes the shrunk picture; any
   *  stable 32 hex will do here). */
  private storeAvatar(bytes: Uint8Array): string {
    let h = 0x811c9dc5;
    for (const b of bytes) h = Math.imul(h ^ b, 0x01000193) >>> 0;
    const id = (h.toString(16).padStart(8, "0") + bytes.length.toString(16).padStart(8, "0")).repeat(2);
    this.avatars.set(id, bytes.slice());
    return id;
  }

  private addNet(name: string, nick: string, op: boolean, others: MemberDto[]): Net {
    const id = hex(32);
    const me = this.member(nick, op, true);
    const net: Net = {
      dto: {
        id,
        name,
        server_url: SERVER,
        my_member: me.id,
        my_nick: nick,
        my_fingerprint: me.fingerprint,
        i_am_op: op,
        member_count: others.length + 1,
        sort: this.nets.size,
      },
      members: [me, ...others],
      channels: [],
      layout: null,
      invites: [],
      generation: 0,
      epoch: others.length + 1,
    };
    this.nets.set(id, net);
    this.openBuffer({ kind: "network", network: id }, name, null, false);
    return net;
  }

  private openBuffer(id: BufferRef, title: string, topic: string | null, closed: boolean, chan?: MockChan): BufferDto {
    const k = bufferKey(id);
    let b = this.bufs.get(k);
    if (!b) {
      b = {
        id,
        title,
        topic,
        unread: 0,
        closed: closed,
        invite_only: chan?.invite_only ?? false,
        group: chan?.group ?? null,
        section: chan?.group ?? null,
        sort: 0,
        mentions: 0,
        last_activity_ms: 0,
        for_you: 0,
        notify: "all",
        read: { seq: 0, at_ms: 0, prev_seq: 0, prev_at_ms: 0 },
      };
      this.bufs.set(k, b);
      this.lines.set(k, []);
      this.emit({ type: "buffer_opened", buffer: { ...b } });
    }
    return b;
  }

  private netDto(n: Net): NetworkDto {
    return { ...n.dto, member_count: n.members.length };
  }

  private networkUpdated(n: Net) {
    this.emit({ type: "network_updated", network: this.netDto(n) });
  }

  private bufferUpdated(b: BufferDto) {
    this.emit({ type: "buffer_updated", buffer: { ...b } });
  }

  private push(
    buffer: BufferRef,
    from: MemberDto | null,
    nick: string,
    kind: LineKindDto,
    text: string,
    replyTo: string | null,
    file: FileDto | null = null,
  ): ChatLineDto {
    this.now += 37_000;
    const mine = from?.is_me ?? false;
    const myNick = buffer.kind === "status" ? null : this.nets.get(buffer.network)?.dto.my_nick ?? null;
    const highlight =
      !mine && kind !== "notice" && buffer.kind === "channel" && (this.highlightWords.get(buffer.network) ?? []).some((w) => mentionRe(w).test(text));
    const mentionsMe =
      !mine && kind !== "notice" && (buffer.kind === "query" || highlight || (myNick !== null && mentionRe(myNick).test(text)));
    const k = bufferKey(buffer);
    const ls = this.lines.get(k)!;
    const line: ChatLineDto = {
      id: kind === "notice" ? null : hex(64),
      buffer,
      from: from?.id ?? null,
      nick,
      // The seed clock for everything, notices too (REDESIGN §10), so seeded history reads in order.
      ts_ms: Math.min(this.now, Date.now()),
      kind,
      text,
      reply_to: replyTo,
      reply_count: 0,
      edited: false,
      reactions: [],
      mine,
      mentions_me: mentionsMe,
      seq: ls.length,
      state: mine && !this.online ? "pending" : "sent",
      failure: null,
      file,
      change: null,
      for_you: null,
    };
    // C16: a membership notice carries its change (seam).
    if (this.nextExtra) Object.assign(line, this.nextExtra);
    this.nextExtra = null;
    ls.push(line);
    const followedReply = this.trackFollow(k, line, ls);
    const replyToMe = !mine && !!replyTo && !!ls.find((l) => l.id === replyTo)?.mine;
    // C14: why this line is for me, strongest reason first
    if (!mine && kind !== "notice") {
      const word = highlight ? (this.highlightWords.get((buffer as { network: string }).network) ?? []).find((w) => mentionRe(w).test(text)) : undefined;
      if (buffer.kind === "query") line.for_you = { kind: "direct" };
      else if (myNick !== null && mentionRe(myNick).test(text)) line.for_you = { kind: "mention" };
      else if (word) line.for_you = { kind: "highlight", word };
      else if (replyToMe) line.for_you = { kind: "reply_to_me" };
      else if (followedReply && replyTo) line.for_you = { kind: "followed_thread", root: this.rootOf(ls, replyTo) };
    }
    if (line.state === "pending") {
      this.queue.push({ id: line.id!, buffer, preview: kind === "action" ? `/me ${text}` : text, created_ms: Date.now(), attempts: 0, last_error: null });
      queueMicrotask(() => this.emitConnectivity());
    }
    const b = this.bufs.get(k)!;
    if (!mine && kind !== "notice") {
      b.unread++;
      if (mentionsMe) b.mentions++;
      // C14: the sidebar's only count (DMs, mentions, highlights, replies to me, followed threads)
      if (b.notify !== "quiet" && (mentionsMe || replyToMe || followedReply)) b.for_you++;
    }
    b.last_activity_ms = line.ts_ms;
    this.emit({ type: "line", line: { ...line } });
    this.bufferUpdated(b);
    if (line.reply_to && b.id.kind !== "status") this.emit({ type: "thread_updated", thread: this.summary(b.id, this.rootOf(ls, line.reply_to)) });
    // reply counts up the ancestor chain
    let parent = replyTo;
    while (parent) {
      const p = ls.find((l) => l.id === parent);
      if (!p) break;
      p.reply_count++;
      this.emit({ type: "line_updated", line: { ...p } });
      parent = p.reply_to;
    }
    return line;
  }

  private notice(buffer: BufferRef, marker: string, text: string) {
    return this.push(buffer, null, marker, "notice", text, null);
  }

  private seed() {
    // The server runs this build's version, so `?update` (GitHub has a newer one) also
    // means the server is behind.
    this.servers_.push({ url: SERVER, ttl_secs: 14 * 86400, version: MOCK_VERSION });
    const berry = this.member("blackberry", true, false);
    const ruffles = this.member("ruffles", false, false);
    const granny = this.member("granny", false, false);
    const scarlet = this.member("scarlet", false, false);
    granny.avatar = this.storeAvatar(MOON_PNG());
    berry.avatar = this.storeAvatar(FIN_PNG());
    const jpod = this.addNet("jpod", "tahlequah", true, [berry, ruffles, granny, scarlet]);
    const nid = jpod.dto.id;
    jpod.channels = [
      mockChan("#general", "Salish Sea · be kind to the pod", { joined: true, member_count: 5 }),
      mockChan("#songs", "calls, dialects, old stories", { member_count: 3 }),
      // A fixed group ID, so #offshore's tag (and every screenshot) is the same each run: #offshore~n7edv4.
      mockChan("#offshore", "ops only", { gid: "00".repeat(16), closed: true, joined: true, member_count: 2, i_created: true }),
      mockChan("#shallows", "where the pod builds things", { joined: true, member_count: 3, group: "Projects" }),
      mockChan("#council", "elders only; ask for an invite", { member_count: 2, invite_only: true, group: "Projects" }),
    ];
    this.notice({ kind: "network", network: nid }, "--", "network jpod: 5 members, you are an op");

    const general = this.chanRef(nid, jpod.channels[0]!);
    this.openBuffer(general, "#general", "Salish Sea · be kind to the pod", false);
    this.notice(general, "-->", "tahlequah joined #general");
    this.notice(general, "--", "topic: Salish Sea · be kind to the pod (set by blackberry)");
    // A morning run (fe-conversation: runs, reactions naming people), then a gap.
    const morning = this.push(general, berry, "blackberry", "privmsg", "morning, pod. the relay went down for a few minutes around six; it's back now.", null);
    this.push(general, berry, "blackberry", "privmsg", "if anything in your outbox looks stuck, that's why. it should drain on its own.", null);
    this.push(general, ruffles, "ruffles", "privmsg", "mine flushed by itself. two queued lines went out the moment it came back, in order.", null);
    morning.reactions.push({ emoji: "🌊", nicks: ["ruffles", "granny"] });
    this.now += 20 * 60_000;
    const root = this.push(general, berry, "blackberry", "privmsg", "has anyone seen a stale join slot after an external commit?", null);
    this.push(general, ruffles, "ruffles", "privmsg", "only when the committer went offline before republishing", root.id);
    const r2 = this.push(general, granny, "granny", "privmsg", "the server says: 409", root.id);
    {
      // a file in the thread (trust P10: the card says how long the server keeps it)
      const bytes = new TextEncoder().encode("18:39 slot claimed\n18:39 republish skipped\n");
      const trace = this.push(general, granny, "granny", "privmsg", "trace from the second device, slot claimed at 18:39 and never released:", root.id, {
        name: "join-slot-trace.log",
        mime: "text/plain",
        size: 38_211,
        cached: false,
        previewable: false,
        media: null,
        openable: true,
      });
      this.files.set(trace.id!, bytes);
    }
    this.push(general, scarlet, "scarlet", "action", "breaches approvingly", null);
    this.push(general, berry, "blackberry", "privmsg", "tahlequah: can you look at the GroupInfo republish path?", null);
    this.push(general, ruffles, "ruffles", "privmsg", "mailboxes rotate every epoch, so the server can't link them", null);
    r2.reactions.push({ emoji: "🌊", nicks: ["tahlequah", "scarlet"] });

    const offshore = this.chanRef(nid, jpod.channels[2]!);
    const offshoreName = this.shown(jpod, jpod.channels[2]!);
    this.openBuffer(offshore, offshoreName, "ops only", true);
    this.notice(offshore, "-->", `you have created ${offshoreName} (secret: not listed; members invite others)`);
    // Membership seams in a closed channel (trust P2).
    this.push(offshore, berry, "blackberry", "privmsg", "rota for the long night is up, check your slots", null);
    this.push(offshore, jpod.members[0]!, "tahlequah", "privmsg", "second for me. who's asking granny?", null);
    this.nextExtra = {
      change: { kind: "added", member: granny.id, nick: "granny", me: false, actor: berry.id, actor_nick: "blackberry", reason: null, can_read: 3, in_progress: false },
    };
    this.notice(offshore, "-->", "blackberry added granny");
    jpod.channels[2]!.members = [jpod.members[0]!.id, berry.id, granny.id];
    jpod.channels[2]!.member_count = 3;
    this.push(offshore, granny, "granny", "privmsg", "the pod says: thanks for having me", null);

    const shallows = this.chanRef(nid, jpod.channels[3]!);
    this.openBuffer(shallows, "#shallows", "where the pod builds things", false, jpod.channels[3]);
    this.notice(shallows, "-->", "tahlequah joined #shallows");
    this.push(shallows, ruffles, "ruffles", "privmsg", "the new kelp survey is up", null);
    {
      // A PDF and a voice note (files: page preview, player), real bytes so both render.
      const pdf = KELP_SURVEY_PDF();
      const p = this.push(shallows, ruffles, "ruffles", "privmsg", "", null, {
        name: "kelp-survey.pdf",
        mime: "application/pdf",
        size: pdf.length,
        cached: false,
        previewable: false,
        media: "pdf",
        openable: true,
      });
      this.files.set(p.id!, pdf);
      const wav = toneWav();
      const a = this.push(shallows, scarlet, "scarlet", "privmsg", "the call I heard off Lime Kiln:", null, {
        name: "pod-call.wav",
        mime: "audio/wav",
        size: wav.length,
        cached: false,
        previewable: false,
        media: "audio",
        openable: true,
      });
      this.files.set(a.id!, wav);
    }

    const q: BufferRef = { kind: "query", network: nid, peer: berry.id };
    this.openBuffer(q, "blackberry", null, false);
    this.push(q, berry, "blackberry", "privmsg", "echolocating, reporting in", null);
    this.push(q, jpod.members[0]!, "tahlequah", "privmsg", "surfacing at dawn", null);

    const sent = this.member("sentinel", true, false);
    const nw = this.addNet("lpod", "tahlequah", false, [sent]);
    nw.channels = [mockChan("#watch", "all quiet", { joined: true, member_count: 2 })];
    const w = this.chanRef(nw.dto.id, nw.channels[0]!);
    this.openBuffer(w, "#watch", "all quiet", false);
    // A long night's log, so scrollback has to page ("load older").
    const save = this.now;
    this.now = Date.now() - 2 * 86_400_000;
    for (let i = 1; i <= 260; i++) this.push(w, sent, "sentinel", "privmsg", `watch log ${i}: nothing stirs`, null);
    this.now = save;
    this.push(w, sent, "sentinel", "privmsg", "all quiet on the wall", null);
    const wb = this.buf(w);
    wb.unread = 1;
    this.seedPhaseR(general, berry);
  }

  // ----- helpers -----

  private chanRef(network: string, c: MockChan): BufferRef {
    return { kind: "channel", network, id: c.gid };
  }
  /** The channels I'm in, for display names and resolution (core: my channel records). */
  private mine(n: Net): MockChan[] {
    return n.channels.filter((c) => c.joined);
  }
  private chanList(cs: MockChan[]): chantag.Chan[] {
    return cs.map((c) => ({ name: c.name, tag: c.closed ? chantag.channelTag(c.gid) : null }));
  }
  /** A channel's display name: `#name`, or `#name~tag` if closed. */
  private shown(n: Net, c: MockChan): string {
    const mine = this.mine(n);
    const i = mine.indexOf(c);
    if (i < 0) return c.name;
    return chantag.displayNames(this.chanList(mine))[i]!;
  }
  /** A channel buffer → its channel. */
  private chan(b: BufferRef): MockChan | undefined {
    if (b.kind !== "channel") return undefined;
    return this.nets.get(b.network)?.channels.find((c) => c.gid === b.id);
  }
  /** Tags can grow when a same-named closed channel arrives (or shrink when one goes). */
  private retitle(n: Net) {
    for (const c of this.mine(n)) {
      const b = this.bufs.get(bufferKey(this.chanRef(n.dto.id, c)));
      const t = this.shown(n, c);
      if (b && b.title !== t) {
        b.title = t;
        this.bufferUpdated(b);
      }
    }
  }

  private net(id: string): Net {
    const n = this.nets.get(id);
    if (!n) throw err("no_such_network", "no such network");
    return n;
  }
  private me(net: Net): MemberDto {
    return net.members.find((m) => m.is_me)!;
  }
  private buf(b: BufferRef): BufferDto {
    const x = this.bufs.get(bufferKey(b));
    if (!x) throw err("no_such_buffer", "no such buffer");
    return x;
  }
  private botReply(buffer: BufferRef, text: string, mine: ChatLineDto) {
    if (!this.online) return;
    if (buffer.kind === "status") return;
    const net = this.net(buffer.network);
    const bots = net.members.filter((m) => !m.is_me);
    const bot = buffer.kind === "query" ? bots.find((m) => m.id === buffer.peer) : bots[seq % bots.length];
    if (!bot) return;
    const reply = BOT_LINES[seq % BOT_LINES.length]!;
    // the thread root it works in (SPEC §8.13): the question's own id, or its thread's root
    const ls = this.lines.get(bufferKey(buffer)) ?? [];
    const thread = text.trim().endsWith("?") ? (mine.reply_to ? this.rootOf(ls, mine.reply_to) : mine.id) : null;
    // It says it's on it, as a bot does (SPEC §8.13); its answer clears that.
    const activity = (t: string | null) =>
      this.emit({ type: "activity", activity: { buffer, member: bot.id, nick: bot.nick, text: t, thread, expires_ms: t === null ? 0 : Date.now() + 120_000 } });
    if (buffer.kind !== "network") activity(thread ? "looking it up" : "");
    setTimeout(() => {
      if (!this.bufs.has(bufferKey(buffer))) return;
      this.push(buffer, bot, bot.nick, "privmsg", reply, thread);
      if (buffer.kind !== "network") activity(null);
    }, this.botDelay);
  }
  private loadSettings(): SettingsDto {
    if (!this.persist) return { ...DEFAULT_SETTINGS };
    try {
      const raw = localStorage.getItem(SETTINGS_KEY);
      return raw ? { ...DEFAULT_SETTINGS, ...(JSON.parse(raw) as Partial<SettingsDto>) } : { ...DEFAULT_SETTINGS };
    } catch {
      return { ...DEFAULT_SETTINGS };
    }
  }

  // ----- app -----

  /** What `?update` pretends GitHub has. */
  private mockUpdate(): UpdateDto | null {
    return this.updateOut
      ? { current: MOCK_VERSION, latest: "0.0.2", url: "https://github.com/vfilby/rainshadow/releases/tag/v0.0.2" }
      : null;
  }

  async updateStatus(): Promise<UpdateCheckDto | null> {
    return this.checkForUpdates();
  }

  async checkForUpdates(): Promise<UpdateCheckDto> {
    const update = this.mockUpdate();
    return { current: MOCK_VERSION, latest: update?.latest ?? MOCK_VERSION, update: update ?? undefined };
  }

  async openUpdate(): Promise<void> {
    if (!this.mockUpdate()) throw { kind: "invalid", message: "no update to open" };
    this.updatesOpened++;
  }

  /** How many times openUpdate ran (tests). */
  updatesOpened = 0;
  private updateOut = false;

  async appInfo(): Promise<AppInfoDto> {
    return {
      version: `${MOCK_VERSION} (mock)`,
      data_dir: this.dataDir,
      data_dir_from_env: false,
      poll_ms: this.settings.poll_ms,
      startup_error: this.startupError,
      locked: !this.startupError && this.dirLocked,
      touch_id_unlock: !this.startupError && this.dirLocked && this.touchId,
      needs_setup: !this.startupError && this.needsSetup,
      touch_id_available: this.touchIdAvailable,
      min_passcode_len: MIN_PASSCODE,
      os: this.os,
    };
  }

  async setupEncryption(passcode: string): Promise<AppInfoDto> {
    if (!this.needsSetup) throw err("invalid", "invalid input: this data dir is already set up");
    // Not `this.checkNew`: `this` is the proxy, which fails core calls until setup is done.
    if ([...passcode].length < MIN_PASSCODE) throw err("invalid", `invalid input: the passcode needs at least ${MIN_PASSCODE} characters`);
    await new Promise((r) => setTimeout(r, 150)); // Argon2id isn't instant either
    this.passcode = passcode;
    this.needsSetup = false;
    return this.appInfo();
  }

  async skipEncryption(): Promise<AppInfoDto> {
    if (!this.needsSetup) throw err("invalid", "invalid input: this data dir is already set up");
    this.needsSetup = false;
    return this.appInfo();
  }

  // ----- encryption at rest -----

  async unlock(passcode: string): Promise<AppInfoDto> {
    if (!this.dirLocked) throw err("invalid", "rainshadow isn't locked");
    await new Promise((r) => setTimeout(r, 150)); // Argon2id isn't instant either
    if (passcode !== this.passcode) throw err("wrong_passcode", "wrong passcode");
    this.dirLocked = false;
    return this.appInfo();
  }

  async unlockTouchId(): Promise<AppInfoDto> {
    if (!this.dirLocked) throw err("invalid", "rainshadow isn't locked");
    if (!this.touchId) throw err("invalid", "Touch ID unlock isn't set up; use the passcode");
    this.dirLocked = false;
    return this.appInfo();
  }

  async encryptionStatus(): Promise<EncryptionDto> {
    return {
      encrypted: this.passcode !== null,
      touch_id: this.touchId,
      touch_id_available: this.touchIdAvailable,
      touch_id_unavailable_reason: this.touchIdAvailable
        ? null
        : "Touch ID unlock needs a signed rainshadow build with a keychain access group (this build isn't); use the passcode",
      min_passcode_len: MIN_PASSCODE,
    };
  }

  private checkNew(p: string) {
    if ([...p].length < MIN_PASSCODE) throw err("invalid", `invalid input: the passcode needs at least ${MIN_PASSCODE} characters`);
  }

  async enableEncryption(passcode: string): Promise<EncryptionDto> {
    if (this.passcode !== null) throw err("invalid", "invalid input: the data dir is already encrypted");
    this.checkNew(passcode);
    this.passcode = passcode;
    return this.encryptionStatus();
  }

  async changePasscode(old: string, next: string): Promise<EncryptionDto> {
    if (this.passcode === null) throw err("invalid", "invalid input: the data dir isn't encrypted");
    this.checkNew(next);
    if (old !== this.passcode) throw err("wrong_passcode", "wrong passcode");
    this.passcode = next;
    return this.encryptionStatus();
  }

  async disableEncryption(passcode: string): Promise<EncryptionDto> {
    if (this.passcode === null) throw err("invalid", "invalid input: the data dir isn't encrypted");
    if (passcode !== this.passcode) throw err("wrong_passcode", "wrong passcode");
    this.passcode = null;
    this.touchId = false;
    return this.encryptionStatus();
  }

  async setTouchId(enabled: boolean): Promise<EncryptionDto> {
    if (this.passcode === null) throw err("invalid", "invalid input: the data dir isn't encrypted");
    if (enabled && !this.touchIdAvailable) throw err("touch_id", (await this.encryptionStatus()).touch_id_unavailable_reason!);
    this.touchId = enabled;
    return this.encryptionStatus();
  }

  private dataDir = "(in-memory mock)";

  async revealDataDir(): Promise<void> {}

  async useDataDir(path: string | null): Promise<AppInfoDto> {
    if (path !== null && !path.startsWith("/") && !path.startsWith("~/")) {
      throw err("invalid", "use a full path, e.g. ~/rainshadow-gui");
    }
    this.dataDir = path ?? "(in-memory mock)";
    this.startupError = null; // a different dir isn't locked
    return this.appInfo();
  }

  async retryStartup(): Promise<AppInfoDto> {
    // In the mock the "other client" has quit by the time you press Retry.
    this.startupError = null;
    return this.appInfo();
  }

  async parseCommand(input: string): Promise<Command> {
    return parseMock(input);
  }

  async commandHelp(): Promise<Array<[string, string]>> {
    return MOCK_HELP;
  }

  /** C19: the receipt, filled from the Rust catalog's templates (lib/effects.ts). */
  async commandEffect(name: string, vars: Array<[string, string]>): Promise<CommandEffectDto | null> {
    return commandEffect(name, vars);
  }


  async pollNow(): Promise<void> {}

  async outbox(): Promise<PendingDto[]> {
    return this.queue.map((q) => ({ ...q }));
  }

  async connectivity(): Promise<ConnectivityDto[]> {
    if (this.servers_.length === 0) return [];
    if (!this.online && this.nextRetry !== null && this.nextRetry < Date.now()) this.nextRetry = Date.now() + RETRY_MS;
    return [
      {
        url: SERVER,
        online: this.online,
        since_ms: this.offlineSince,
        last_ok_ms: this.online ? Date.now() : null,
        queued: this.queue.length,
        next_retry_ms: this.online ? null : this.nextRetry,
      },
    ];
  }

  async retryNow(): Promise<void> {
    if (this.online) return;
    if (this.reachableOnRetry) {
      this.setReachable(true);
      return;
    }
    this.queue.forEach((q) => {
      q.attempts++;
      q.last_error = "connection refused";
    });
    this.nextRetry = Date.now() + RETRY_MS;
    this.emitConnectivity();
  }

  async discardPending(id: string): Promise<void> {
    // Like core: queued or failed, the message is dropped and its line removed for good.
    const i = this.queue.findIndex((q) => q.id === id);
    let buffer: BufferRef | null = null;
    if (i >= 0) buffer = this.queue.splice(i, 1)[0]!.buffer;
    else {
      for (const ls of this.lines.values()) {
        const l = ls.find((x) => x.id === id && x.state === "failed");
        if (l) buffer = l.buffer;
      }
    }
    if (!buffer) throw err("no_such_msgid", `nothing queued or failed with id ${id.slice(0, 6)}`);
    const ls = this.lines.get(bufferKey(buffer)) ?? [];
    const gone = ls.find((x) => x.id === id);
    this.lines.set(bufferKey(buffer), ls.filter((x) => x.id !== id));
    this.emit({ type: "line_removed", buffer, id });
    const parent = gone?.reply_to ? ls.find((x) => x.id === gone.reply_to) : undefined;
    if (parent && parent.reply_count > 0) {
      parent.reply_count--;
      this.emit({ type: "line_updated", line: { ...parent } });
    }
    this.emitConnectivity();
  }

  async retryPending(id: string): Promise<void> {
    let line: ChatLineDto | undefined;
    for (const ls of this.lines.values()) line ??= ls.find((x) => x.id === id && x.state === "failed");
    if (!line) throw err("invalid", "that message didn't fail");
    this.queue.push({
      id,
      buffer: line.buffer,
      preview: line.kind === "action" ? `/me ${line.text}` : line.text,
      created_ms: line.ts_ms,
      attempts: 0,
      last_error: null,
    });
    this.setState(line.buffer, id, "pending", null);
    if (this.online) this.flush();
    this.emitConnectivity();
  }

  async getSettings(): Promise<SettingsDto> {
    return { ...this.settings };
  }

  async setSettings(s: SettingsDto): Promise<SettingsDto> {
    this.settings = {
      ...s,
      poll_ms: Math.max(250, Math.round(s.poll_ms)),
      font_size: Math.min(24, Math.max(10, Math.round(s.font_size))),
      ui_scale: Math.min(200, Math.max(80, Math.round(s.ui_scale))),
      custom_font: s.custom_font.replace(/[^\p{L}\p{N} _.-]/gu, "").replace(/\s+/g, " ").trim().slice(0, 64),
      sidebar_width: Math.min(480, Math.max(180, Math.round(s.sidebar_width))),
      thread_width: Math.min(900, Math.max(320, Math.round(s.thread_width))),
    };
    if (this.persist) {
      try {
        localStorage.setItem(SETTINGS_KEY, JSON.stringify(this.settings));
      } catch {
        // ignore
      }
    }
    return { ...this.settings };
  }

  async setViewState(focusedBuffer: BufferRef | null): Promise<void> {
    this.viewing = focusedBuffer;
  }

  // ----- servers -----

  async servers() {
    return [...this.servers_];
  }

  async moveServer(from: string, to: string, _force: boolean) {
    const s = this.servers_.find((x) => x.url === from.replace(/\/+$/, ""));
    if (!s) throw err("invalid", `nothing uses ${from}`);
    s.url = to.replace(/\/+$/, "");
    return 0;
  }

  /** Servers come with links: remember one the first time a link names it. */
  private useServer(url: string) {
    if (!this.servers_.some((x) => x.url === url)) this.servers_.push({ url, ttl_secs: 14 * 86400 });
  }

  // ----- networks -----

  async networks() {
    return [...this.nets.values()].map((n) => this.netDto(n)).sort((a, b) => a.sort - b.sort);
  }

  async moveChannel(channel: BufferRef, section: string, before: BufferRef | null): Promise<void> {
    if (channel.kind !== "channel") throw err("invalid", "invalid input: only channels go in sections");
    const name = this.sectionName(section);
    const b = this.buf(channel);
    const s = this.sections(channel.network).map((x) => ({ ...x, channels: x.channels.filter((c) => c !== b) }));
    let at = s.find((x) => x.name.toLowerCase() === name.toLowerCase());
    if (!at) s.push((at = { name, channels: [] }));
    const i = before ? at.channels.findIndex((c) => bufferKey(c.id) === bufferKey(before)) : -1;
    at.channels.splice(i >= 0 ? i : at.channels.length, 0, b);
    this.storeSections(channel.network, s);
  }

  async stepChannel(channel: BufferRef, up: boolean): Promise<void> {
    if (channel.kind !== "channel") throw err("invalid", "invalid input: only channels go in sections");
    const b = this.buf(channel);
    const s = this.sections(channel.network);
    const si = s.findIndex((x) => x.channels.includes(b));
    const cs = s[si]!.channels;
    const ci = cs.indexOf(b);
    if (up && ci > 0) [cs[ci - 1], cs[ci]] = [cs[ci]!, cs[ci - 1]!];
    else if (up && si > 0) s[si - 1]!.channels.push(...cs.splice(ci, 1));
    else if (!up && ci + 1 < cs.length) [cs[ci + 1], cs[ci]] = [cs[ci]!, cs[ci + 1]!];
    else if (!up && si + 1 < s.length) s[si + 1]!.channels.unshift(...cs.splice(ci, 1));
    else return;
    this.storeSections(channel.network, s);
  }

  private sectionAt(s: Array<{ name: string }>, name: string): number {
    const i = s.findIndex((x) => x.name !== "" && x.name.toLowerCase() === name.toLowerCase());
    if (i < 0) throw err("invalid", `invalid input: no section called ${name}`);
    return i;
  }

  async moveSection(network: string, name: string, before: string | null): Promise<void> {
    const s = this.sections(network);
    const [sec] = s.splice(this.sectionAt(s, name), 1);
    const i = before === null ? -1 : s.findIndex((x) => x.name.toLowerCase() === before.toLowerCase());
    s.splice(i >= 0 ? i : s.length, 0, sec!);
    this.storeSections(network, s);
  }

  async stepSection(network: string, name: string, up: boolean): Promise<void> {
    const s = this.sections(network);
    const i = this.sectionAt(s, name);
    const j = up ? i - 1 : i + 1;
    if (j < 0 || j >= s.length || s[j]!.name === "") return;
    [s[i], s[j]] = [s[j]!, s[i]!];
    this.storeSections(network, s);
  }

  async renameSection(network: string, from: string, to: string): Promise<void> {
    const name = this.sectionName(to);
    const s = this.sections(network);
    const i = this.sectionAt(s, from);
    const j = s.findIndex((x) => x.name.toLowerCase() === name.toLowerCase());
    if (j >= 0 && j !== i) s[j]!.channels.push(...s.splice(i, 1)[0]!.channels);
    else s[i]!.name = name;
    this.storeSections(network, s);
  }

  async resetLayout(network: string): Promise<void> {
    this.net(network).layout = null;
    this.relayout(network);
  }

  private storeNetworkOrder(order: string[]) {
    order.forEach((id, i) => {
      const n = this.net(id);
      if (n.dto.sort !== i) {
        n.dto.sort = i;
        this.networkUpdated(n);
      }
    });
  }

  async moveNetwork(network: string, before: string | null): Promise<void> {
    this.net(network);
    const order = (await this.networks()).map((n) => n.id).filter((id) => id !== network);
    const i = before === null ? -1 : order.indexOf(before);
    order.splice(i >= 0 ? i : order.length, 0, network);
    this.storeNetworkOrder(order);
  }

  async stepNetwork(network: string, up: boolean): Promise<void> {
    const order = (await this.networks()).map((n) => n.id);
    const i = order.indexOf(network);
    const j = up ? i - 1 : i + 1;
    if (i < 0 || j < 0 || j >= order.length) return;
    [order[i], order[j]] = [order[j]!, order[i]!];
    this.storeNetworkOrder(order);
  }

  async createNetwork(link: string, name: string, nick: string): Promise<string> {
    const at = link.indexOf("rainshadow://");
    const clean = (at >= 0 ? link.slice(at) : link).replace(/[\s─-╿]/g, "");
    if (/^rainshadow:\/\/[^/?#]+\/join\?/.test(clean)) {
      throw err("protocol", "protocol: invite link: that is an invite link (use it to join a network); creating a network needs a creation link from the server's owner");
    }
    const m = /^rainshadow:\/\/([A-Za-z0-9.:[\]-]+)\/create\?(.*)$/.exec(clean);
    if (!m) throw err("protocol", "protocol: invite link: not a rainshadow:// creation link");
    const q = new URLSearchParams(m[2]);
    if (q.get("v") !== "3") throw err("protocol", "protocol: invite link: this link is from an older/newer rainshadow");
    const ticket = q.get("t") ?? "";
    if (!/^[A-Za-z0-9_-]{1,128}$/.test(ticket)) throw err("protocol", "protocol: invite link: bad ticket");
    if (!name.trim()) throw err("invalid", "invalid input: network name required");
    if (!nick.trim()) throw err("invalid", "invalid input: nick required");
    this.needOnline("creating a network");
    if (this.usedTickets.has(ticket)) {
      throw err("transport", "transport: the server refused the creation ticket (unknown, already used or expired)");
    }
    this.usedTickets.add(ticket);
    const url = `${q.get("tls") === "1" ? "https" : "http"}://${m[1]}`;
    this.useServer(url);
    const n = this.addNet(name, nick, true, []);
    n.dto.server_url = url;
    this.notice({ kind: "network", network: n.dto.id }, "--", `created network ${name}; you are ${nick} (@)`);
    return n.dto.id;
  }

  async createInvite(network: string, note: string | null = null): Promise<string> {
    this.needOnline("creating an invite");
    const n = this.net(network);
    if (!n.dto.i_am_op) throw err("not_permitted", "not permitted: only ops can invite to the network");
    // the link carries my fingerprint, so the joiner sees the same code I read them
    const link = `rainshadow://${n.dto.server_url.replace(/^https?:\/\//, "")}/join?v=3&tls=${n.dto.server_url.startsWith("https") ? 1 : 0}&s=${b64(43)}&fp=${fpToB64(n.dto.my_fingerprint)}`;
    n.invites.push({ id: hex(16), created_ms: Date.now(), used: false, link, note: note?.trim() || null });
    return link;
  }

  /** C20: change or clear an invite's local note. */
  async setInviteNote(network: string, id: string, note: string | null): Promise<void> {
    const inv = this.net(network).invites.find((i) => i.id === id);
    if (!inv) throw err("invalid", "invalid input: no such invite");
    inv.note = note?.trim() || null;
  }

  /** Test/dev hook: a member says `text` in the buffer titled `title` (first match). */
  say(title: string, nick: string, text: string): void {
    const b = [...this.bufs.values()].find((x) => x.title === title);
    if (!b || b.id.kind === "status") return;
    const m = this.net(b.id.network).members.find((x) => x.nick === nick);
    if (m) this.push(b.id, m, nick, "privmsg", text, null);
  }

  /** Test/dev hook: someone asks to join with my newest unused invite and is admitted. */
  useInvite(network: string, nick: string): MemberDto | null {
    const n = this.net(network);
    const inv = [...n.invites].reverse().find((i) => !i.used);
    if (!inv) return null;
    inv.used = true;
    const m = this.member(nick, false, false);
    n.members.push(m);
    this.notice({ kind: "network", network }, "-->", `${nick} joined ${n.dto.name}`);
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
    this.networkUpdated(n);
    return m;
  }

  async joinNetwork(link: string, nick: string): Promise<void> {
    this.needOnline("joining");
    const at = link.indexOf("rainshadow://");
    const clean = (at >= 0 ? link.slice(at) : link).replace(/[\s─-╿]/g, "");
    if (!clean.startsWith("rainshadow://")) throw err("protocol", "protocol: not rainshadow://");
    if (/^rainshadow:\/\/[^/?#]+\/create\?/.test(clean)) {
      throw err("protocol", "protocol: invite link: that is a creation link (use it to create a network); joining needs an invite link from someone on the network");
    }
    if (!/[?&]fp=[A-Za-z0-9_-]{22}/.test(clean)) throw err("protocol", "protocol: invite link is missing its fingerprint");
    if (!nick.trim()) throw err("invalid", "invalid input: nick required");
    const already = this.usedLinks.get(clean);
    if (already) throw err("invalid", `invalid input: you're already on ${already} (this invite is from inviter)`);
    for (const n of this.nets.values()) {
      if (n.invites.some((i) => i.link === clean)) {
        throw err("invalid", `invalid input: you're already on ${n.dto.name} (this invite is from ${n.dto.my_nick})`);
      }
    }
    if (this.usedLinks.has(`pending:${clean}`)) {
      throw err("invalid", "invalid input: a join for this network is already waiting for the inviter to accept");
    }
    this.usedLinks.set(`pending:${clean}`, "");
    const host = /^rainshadow:\/\/([^/?#]+)/.exec(clean)?.[1] ?? "?";
    const serverUrl = `${/[?&]tls=1/.test(clean) ? "https" : "http"}://${host}`;
    this.useServer(serverUrl);
    const pj: PendingJoinDto = {
      id: hex(16),
      server_url: serverUrl,
      // The inviter's fingerprint comes from the link and stays the same through the join.
      inviter_fingerprint: fpFromLink(clean),
      nick,
      since_ms: Date.now(),
      link_code: null,
    };
    this.pending.push(pj);
    this.usedLinks.set(`pending:${clean}`, pj.id); // so a cancel frees the link again
    this.emit({ type: "status", buffer: { kind: "status" }, text: "join request sent; waiting for the inviter to accept" });
    setTimeout(() => {
      if (!this.pending.some((p) => p.id === pj.id)) return; // cancelled
      this.pending = this.pending.filter((p) => p.id !== pj.id);
      this.usedLinks.delete(`pending:${clean}`);
      const inviter = { ...this.member("inviter", true, false), fingerprint: pj.inviter_fingerprint };
      const n = this.addNet(`pod-${hex(3)}`, nick, false, [inviter]);
      n.dto.server_url = serverUrl;
      this.usedLinks.set(clean, n.dto.name);
      this.notice({ kind: "network", network: n.dto.id }, "-->", `${nick} joined ${n.dto.name}`);
      this.emit({ type: "network_joined", network: this.netDto(n) });
    }, this.joinDelay);
  }

  async leaveNetwork(network: string, _recoveryKey: string | null = null): Promise<void> {
    this.needOnline("leaving");
    const n = this.net(network);
    for (const [k, b] of [...this.bufs.entries()]) {
      if (b.id.kind !== "status" && b.id.network === network) {
        this.bufs.delete(k);
        this.lines.delete(k);
        this.emit({ type: "buffer_closed", buffer: b.id });
      }
    }
    this.nets.delete(network);
    this.emit({ type: "status", buffer: { kind: "status" }, text: `left network ${n.dto.name}` });
    this.emit({ type: "network_left", network });
  }

  async pendingJoins(): Promise<PendingJoinDto[]> {
    return [...this.pending];
  }

  async cancelJoin(id: string): Promise<void> {
    if (!this.pending.some((p) => p.id === id)) throw err("invalid", "invalid input: no such pending join");
    this.pending = this.pending.filter((p) => p.id !== id);
    for (const [k, v] of this.usedLinks) if (k.startsWith("pending:") && v === id) this.usedLinks.delete(k);
    this.emit({ type: "status", buffer: { kind: "status" }, text: "join cancelled" });
  }

  // ----- devices (SPEC §3.2): the mock has just this one -----
  /** Unnamed devices go by a made-up name from their fingerprint (core: `Fingerprint::moniker`). */
  private deviceName = "dusky-orca";
  private otherDevices: DeviceDto[] = [];

  async createDeviceLink(network: string): Promise<string> {
    this.needOnline("making a device link");
    const n = this.net(network);
    return `rainshadow://${n.dto.server_url.replace(/^https?:\/\//, "")}/device?v=3&tls=${n.dto.server_url.startsWith("https") ? 1 : 0}&s=${b64(43)}&fp=${fpToB64(n.dto.my_fingerprint)}&m=${b64(22)}`;
  }

  async addDevice(_link: string): Promise<void> {
    throw err("invalid", "invalid input: the demo can't add devices");
  }

  async confirmDeviceLink(_code: string): Promise<string> {
    throw err("invalid", "invalid input: no device waiting to be added shows that code");
  }

  async deviceLinkRequests(): Promise<DeviceLinkRequestDto[]> {
    return [];
  }

  async devices(network: string): Promise<DeviceDto[]> {
    return [{ name: this.deviceName, fingerprint: this.net(network).dto.my_fingerprint, this_device: true }, ...this.otherDevices];
  }

  /** Test/dev hook: another device of mine uses the device link and is in. Its history on
   *  every network is then owed by this device (`finishHistory` sends it). */
  useDeviceLink(name = "amber-heron"): DeviceDto {
    const d = { name, fingerprint: fp(), this_device: false };
    this.otherDevices.push(d);
    for (const n of this.nets.values()) this.setTransfer({ network: n.dto.id, device: name, fingerprint: d.fingerprint, state: "pending", error: null, at_ms: Date.now() });
    return d;
  }

  /** Test/dev hook: the history uploads for the linked device finish (or fail with `error`). */
  finishHistory(error: string | null = null): void {
    for (const t of this.transfers) {
      if (t.state === "done" || t.state === "failed") continue;
      this.setTransfer({ ...t, state: error ? "failed" : "done", error, at_ms: Date.now() });
    }
  }

  private transfers: HistoryTransferDto[] = [];

  private setTransfer(t: HistoryTransferDto): void {
    const i = this.transfers.findIndex((x) => x.network === t.network && x.fingerprint === t.fingerprint);
    if (i >= 0) this.transfers[i] = t;
    else this.transfers.push(t);
    this.emit({ type: "history_transfer", transfer: { ...t } });
  }

  async historyTransfers(): Promise<HistoryTransferDto[]> {
    return this.transfers.map((t) => ({ ...t }));
  }

  async quit(): Promise<void> {}

  async removeDevice(_network: string, _fingerprint: string, _recoveryKey: string | null = null): Promise<void> {
    throw err("invalid", "invalid input: none of your other devices has that fingerprint");
  }

  // ----- account recovery (SPEC §3.3): the mock has a key once you make one -----
  private recoverySetUpMs: number | null = null;
  private recoveryGating = true;

  /** 32 Crockford base32 characters in groups of four, like the real key (no checksum). */
  private static fakeKey(): string {
    const alphabet = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    const groups: string[] = [];
    for (let g = 0; g < 8; g++) {
      let s = "";
      for (let i = 0; i < 4; i++) s += alphabet[Math.floor(Math.random() * 32)];
      groups.push(s);
    }
    return groups.join("-");
  }

  private recoverySkipped = false;

  async skipRecovery(): Promise<void> {
    this.recoverySkipped = true;
  }

  async recoveryStatus(): Promise<RecoveryStatusDto> {
    return {
      suggested: this.recoverySetUpMs === null && !this.recoverySkipped && this.nets.size > 0,
      set_up: this.recoverySetUpMs !== null,
      set_up_ms: this.recoverySetUpMs,
      gating: this.recoveryGating,
      key_cached: false,
      networks: [...this.nets.values()].map((n) => ({
        network: n.dto.id,
        name: n.dto.name,
        bound: this.recoverySetUpMs !== null,
        gating: this.recoverySetUpMs !== null && this.recoveryGating,
        waiting_on: [],
      })),
    };
  }

  async recoverySetup(): Promise<string> {
    if (this.recoverySetUpMs !== null) throw err("invalid", "invalid input: this account already has a recovery key");
    this.recoverySetUpMs = Date.now();
    return MockBackend.fakeKey();
  }

  async recoveryRotate(oldKey: string): Promise<string> {
    if (this.recoverySetUpMs === null) throw err("invalid", "invalid input: no recovery key to replace");
    if (!/^[0-9A-Za-z-\s]{32,}$/.test(oldKey)) throw err("invalid", "invalid input: that isn't a recovery key");
    this.recoverySetUpMs = Date.now();
    return MockBackend.fakeKey();
  }

  async setRecoveryGating(on: boolean, recoveryKey: string | null = null): Promise<void> {
    if (this.recoverySetUpMs !== null && this.recoveryGating !== on && !recoveryKey) {
      throw err("recovery_key_required", "changing whether unlinking a device takes the key needs your recovery key");
    }
    this.recoveryGating = on;
  }

  async createRecoveryLink(network: string, nick: string): Promise<string> {
    this.needOnline("making a recovery link");
    const n = this.net(network);
    if (!(await this.names({ kind: "network", network })).some((m) => m.nick === nick)) throw err("no_such_nick", `no such nick ${nick}`);
    return `rainshadow://${n.dto.server_url.replace(/^https?:\/\//, "")}/recover?v=3&tls=${n.dto.server_url.startsWith("https") ? 1 : 0}&s=${b64(43)}&fp=${fpToB64(n.dto.my_fingerprint)}&m=${b64(22)}`;
  }

  async recoverNetwork(_link: string, recoveryKey: string | null, _nick: string): Promise<void> {
    if (!recoveryKey) throw err("recovery_key_required", "recovering your identity needs your recovery key");
    throw err("invalid", "invalid input: the demo can't recover an identity");
  }

  async forgetRecoveryKey(): Promise<void> {}

  async setDeviceName(name: string): Promise<void> {
    this.deviceName = name.trim();
  }

  async requestHistory(_buffer: BufferRef, _days: number): Promise<void> {
    throw err("invalid", "invalid input: none of your other devices is on this network yet (link one with /device link)");
  }

  async invites(network: string): Promise<InviteDto[]> {
    return this.net(network).invites.map(({ id, created_ms, used, note }) => ({ id, created_ms, used, note: note ?? null }));
  }

  async revokeInvite(network: string, id: string): Promise<void> {
    const n = this.net(network);
    const inv = n.invites.find((i) => i.id === id);
    if (!inv) throw err("invalid", "invalid input: no such invite");
    if (inv.used) throw err("invalid", "invalid input: that invite was already used");
    n.invites = n.invites.filter((i) => i.id !== id);
  }

  async setNick(network: string, nick: string) {
    this.needOnline("/nick");
    const n = this.net(network);
    if (n.members.some((m) => m.nick === nick && !m.is_me)) throw err("invalid", `invalid input: nick ${nick} is taken`);
    const old = n.dto.my_nick;
    this.me(n).nick = nick;
    n.dto.my_nick = nick;
    this.notice({ kind: "network", network }, "--", `${old} is now known as ${nick}`);
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
    this.networkUpdated(n);
  }

  async setAvatar(bytes: Uint8Array) {
    this.needOnline("changing your picture");
    if (!sniffImage(bytes)) throw err("invalid", "invalid input: not a PNG, JPEG, GIF or WebP picture");
    this.putMyAvatar(this.storeAvatar(bytes));
  }

  async clearAvatar() {
    this.needOnline("removing your picture");
    this.putMyAvatar(null);
  }

  async myAvatar() {
    return this.myAvatar_;
  }

  async avatarImage(id: string) {
    const b = this.avatars.get(id);
    if (!b) throw err("invalid", "invalid input: no such picture");
    return b.slice().buffer as ArrayBuffer;
  }

  /** My picture on every network; every buffer there hears `members_changed` (as in core). */
  private putMyAvatar(id: string | null) {
    this.myAvatar_ = id;
    for (const n of this.nets.values()) {
      this.me(n).avatar = id;
      for (const b of this.bufs.values()) {
        if (b.id.kind !== "status" && b.id.network === n.dto.id) this.emit({ type: "members_changed", buffer: b.id });
      }
    }
  }

  async setOp(network: string, nick: string, grant: boolean) {
    this.needOnline("/op");
    const n = this.net(network);
    if (!n.dto.i_am_op) throw err("not_permitted", "not permitted: you are not an op");
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    m.op = grant;
    this.notice({ kind: "network", network }, "--", `mode ${grant ? "+o" : "-o"} ${nick} by ${n.dto.my_nick}`);
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
    this.networkUpdated(n);
  }

  async kickFromNetwork(network: string, nick: string, reason: string | null): Promise<void> {
    this.needOnline("/network kick");
    const n = this.net(network);
    if (!n.dto.i_am_op) throw err("not_permitted", "not permitted: only ops can remove someone from the network");
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    if (m.is_me) throw err("invalid", "invalid input: you can't kick yourself; use /network leave");
    n.members = n.members.filter((x) => x !== m);
    // A removal starts a new generation (network secret and write key, SPEC §7.4).
    n.generation++;
    n.epoch++;
    const nb: BufferRef = { kind: "network", network };
    this.notice(nb, "<--", `${nick} was removed from ${n.dto.name} by ${n.dto.my_nick}`);
    if (reason) this.push(nb, this.me(n), n.dto.my_nick, "privmsg", reason, null);
    this.emit({ type: "members_changed", buffer: nb });
    // The cascade takes them out of channels; a query with them is dropped.
    for (const c of n.channels.filter((c) => c.joined && c.member_count !== null)) {
      c.member_count = Math.max(1, Math.min(c.member_count!, n.members.length));
      this.emit({ type: "members_changed", buffer: this.chanRef(network, c) });
    }
    const q: BufferRef = { kind: "query", network, peer: m.id };
    if (this.bufs.delete(bufferKey(q))) {
      this.lines.delete(bufferKey(q));
      this.emit({ type: "buffer_closed", buffer: q });
    }
    this.networkUpdated(n);
  }

  // ----- channels -----

  async listChannels(network: string): Promise<ChannelDto[]> {
    const n = this.net(network);
    return n.channels
      .filter((c) => !c.closed || c.joined)
      .map((c) => ({
        name: c.name,
        display: this.shown(n, c),
        buffer: c.joined ? this.chanRef(network, c) : null,
        topic: c.topic,
        closed: c.closed,
        joined: c.joined,
        member_count: c.member_count,
        i_created: c.i_created,
        invite_only: c.invite_only,
        group: c.group,
        can_manage: c.joined && !c.closed && (n.dto.i_am_op || c.i_created),
      }))
      .sort((a, b) => a.display.localeCompare(b.display));
  }

  async createChannel(network: string, name: string, closed: boolean): Promise<BufferRef> {
    this.needOnline("/join");
    const n = this.net(network);
    const chan = name.startsWith("#") ? name.toLowerCase() : `#${name.toLowerCase()}`;
    if (!/^#[a-z0-9_-]{1,31}$/.test(chan)) throw err("invalid", `invalid input: invalid channel "${chan}"`);
    // Open names are unique (the directory); a closed channel is always a new one.
    if (!closed && n.channels.some((c) => c.name === chan && !c.closed && c.joined))
      throw err("invalid", `invalid input: you are already in ${chan}`);
    if (!closed && n.channels.some((c) => c.name === chan && !c.closed))
      throw err("invalid", `invalid input: ${chan} already exists in the directory; use /join ${chan}`);
    const c = mockChan(chan, "", { closed, joined: true, member_count: 1, i_created: true });
    n.channels.push(c);
    const id = this.chanRef(network, c);
    const shown = this.shown(n, c);
    this.openBuffer(id, shown, null, closed, c);
    this.retitle(n);
    this.notice(id, "-->", `you have created ${shown}${closed ? " (secret: not listed; members invite others)" : ""}`);
    if (!closed) this.emit({ type: "directory_changed", network });
    return id;
  }

  async joinChannel(network: string, name: string): Promise<BufferRef> {
    const n = this.net(network);
    const chan = name.startsWith("#") ? name.toLowerCase() : `#${name.toLowerCase()}`;
    // `#name~tag`: one of my closed channels; a bare name is always the open one.
    if (chan.includes("~")) return this.resolveChannel(network, chan);
    const mine = n.channels.find((x) => x.name === chan && !x.closed && x.joined);
    if (mine) return this.chanRef(network, mine);
    this.needOnline("/join");
    const c = n.channels.find((x) => x.name === chan && !x.closed);
    if (!c) throw err("no_such_channel", `no such channel ${chan}`);
    if (c.invite_only && !c.joined) throw err("not_permitted", `not permitted: ${chan} is invite-only: ask someone in it to /invite you`);
    c.joined = true;
    const id = this.chanRef(network, c);
    this.openBuffer(id, chan, c.topic || null, false, c);
    this.notice(id, "-->", `${n.dto.my_nick} has joined ${chan}`);
    if (c.topic) this.emit({ type: "topic", buffer: id, topic: c.topic, by: null });
    return id;
  }

  async resolveChannel(network: string, input: string): Promise<BufferRef> {
    const n = this.net(network);
    const t = input.trim().toLowerCase();
    const typed = t.startsWith("#") ? t : `#${t}`;
    const mine = this.mine(n);
    const list = this.chanList(mine);
    const r = chantag.resolve(typed, list);
    switch (r.kind) {
      case "one":
        return this.chanRef(network, mine[r.index]!);
      case "none":
        throw err("no_such_channel", `no such channel ${typed}`);
      case "invalid":
        throw err("invalid", `invalid input: ${r.message}`);
      case "ambiguous": {
        const shown = chantag.displayNames(list);
        throw err("ambiguous_channel", `${typed} could be any of ${r.indices.map((i) => shown[i]).join(", ")}; type the one you mean`);
      }
    }
  }

  /** Test/dev hook: someone invites me to a channel (core: an accepted Welcome). */
  inviteMe(network: string, name: string, closed: boolean, gid: string = hex(32)): BufferRef {
    const n = this.net(network);
    const c = mockChan(name, "", { gid, closed, joined: true, member_count: 2 });
    n.channels.push(c);
    const id = this.chanRef(network, c);
    const shown = this.shown(n, c);
    this.openBuffer(id, shown, null, closed);
    this.retitle(n);
    this.notice(id, "-->", `${n.members.find((m) => !m.is_me)?.nick ?? "someone"} invited you to ${shown}`);
    return id;
  }

  async invite(channel: BufferRef, nick: string) {
    this.needOnline("/invite");
    if (channel.kind !== "channel") throw err("invalid", "invalid input: /invite needs a channel");
    const n = this.net(channel.network);
    if (!n.members.some((m) => m.nick === nick)) throw err("no_such_nick", `no such nick ${nick}`);
    const c = this.chan(channel);
    if (c && c.member_count !== null) c.member_count = Math.min(n.members.length, c.member_count + 1);
    const added = n.members.find((m) => m.nick === nick);
    if (c?.members && added && !c.members.includes(added.id)) c.members.push(added.id);
    const who = n.members.find((m) => m.nick === nick)!;
    const me = this.me(n);
    this.nextExtra = {
      change: { kind: "added", member: who.id, nick, me: false, actor: me.id, actor_nick: me.nick, reason: null, can_read: c?.member_count ?? null, in_progress: false },
    };
    this.notice(channel, "-->", `${nick} was invited by ${n.dto.my_nick}`);
    this.emit({ type: "members_changed", buffer: channel });
  }

  async kick(channel: BufferRef, nick: string, reason: string | null): Promise<void> {
    this.needOnline("/kick");
    if (channel.kind !== "channel") throw err("invalid", "invalid input: /kick works in channels");
    const n = this.net(channel.network);
    const created = this.chan(channel)?.i_created ?? false;
    if (!n.dto.i_am_op && !created) throw err("not_permitted", "not permitted: only network ops or the channel's creator can kick");
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    if (m.is_me) throw err("invalid", "invalid input: use /part to leave");
    const c = this.chan(channel);
    if (c && c.member_count !== null) c.member_count = Math.max(1, c.member_count - 1);
    if (c?.members) c.members = c.members.filter((x) => x !== m.id);
    // Like core: an authenticated removal notice, then the reason as ordinary chat.
    const me = this.me(n);
    const change = { kind: "removing" as const, member: m.id, nick, me: false, actor: me.id, actor_nick: me.nick, reason, can_read: null, in_progress: true };
    this.nextExtra = { change };
    const seam = this.notice(channel, "<--", `${nick} was removed from ${c ? this.shown(n, c) : "the channel"} by ${n.dto.my_nick}`);
    if (reason) this.push(channel, this.me(n), n.dto.my_nick, "action", `removed ${nick}: ${reason}`, null);
    this.emit({ type: "members_changed", buffer: channel });
    // The removal lands with the next commit: the seam settles ("removing…" → removed).
    setTimeout(() => {
      seam.change = { ...change, kind: "removed", in_progress: false, can_read: c?.member_count ?? null };
      this.emit({ type: "seam_updated", line: { ...seam } });
    }, this.botDelay);
  }

  async part(buffer: BufferRef, reason: string | null) {
    this.needOnline("/part");
    if (buffer.kind !== "channel" && buffer.kind !== "query")
      throw err("invalid", "invalid input: can only /part channels and queries");
    const c = this.chan(buffer);
    if (c) c.joined = false;
    void reason;
    this.bufs.delete(bufferKey(buffer));
    this.lines.delete(bufferKey(buffer));
    this.emit({ type: "buffer_closed", buffer });
    if (buffer.kind === "channel") this.retitle(this.net(buffer.network));
  }

  async setTopic(channel: BufferRef, topic: string) {
    if (channel.kind !== "channel") throw err("invalid", "invalid input: /topic needs a channel");
    const n = this.net(channel.network);
    const c = this.chan(channel);
    if (c) c.topic = topic;
    const b = this.buf(channel);
    b.topic = topic;
    this.emit({ type: "topic", buffer: channel, topic, by: n.dto.my_nick });
    this.bufferUpdated(b);
    this.notice(channel, "--", `${n.dto.my_nick} set the topic: ${topic}`);
  }

  /**
   * Core's `hook_manager` (SPEC §8.12): a channel I'm in where I may make or remove hooks:
   * its creator or a network op in a listed channel, any member in a secret one.
   */
  private hookChannel(channel: BufferRef, what: string): { n: Net; c: MockChan } {
    if (channel.kind !== "channel") throw err("invalid", `invalid input: ${what} works in channels`);
    const n = this.net(channel.network);
    const c = this.chan(channel);
    if (!c || !c.joined) throw err("no_such_buffer", "no such buffer");
    return { n, c };
  }

  private hookManager(channel: BufferRef, what: string): { n: Net; c: MockChan } {
    const { n, c } = this.hookChannel(channel, what);
    this.needOnline(what);
    if (!c.closed && !n.dto.i_am_op && !c.i_created) {
      throw err("not_permitted", `not permitted: only ${c.name}'s creator or a network op can ${what}`);
    }
    return { n, c };
  }

  async hookAdd(channel: BufferRef, name: string): Promise<string> {
    const { n, c } = this.hookManager(channel, "add a webhook");
    if (!/^[^\s\p{C}]{1,32}$/u.test(name)) throw err("invalid", "invalid input: a hook name is 1-32 characters with no spaces");
    const hooks = (c.hooks ??= []);
    if (hooks.some((h) => h.name === name)) throw err("invalid", `invalid input: this channel already has a hook named ${name}`);
    if (n.members.some((m) => m.nick === name)) throw err("invalid", `invalid input: ${name} is a member's nick; pick another name for the hook`);
    if (hooks.length >= 16) throw err("invalid", "invalid input: a channel has at most 16 hooks");
    const link = `rainshadow://${SERVER_HOST}/hook?v=3&tls=0&id=${hex(16)}&r=${hex(32)}&t=${hex(16)}&a=${hex(32)}`;
    hooks.push({ name, id: hex(16), link, created_by: n.dto.my_nick, mine: true, rotations: 0 });
    this.notice(channel, "==", `webhook ~${name} added by ${n.dto.my_nick}`);
    return link;
  }

  async hooks(channel: BufferRef): Promise<HookDto[]> {
    const { c } = this.hookChannel(channel, "/hook");
    return (c.hooks ?? []).map((h) => ({ ...h }));
  }

  async hookLink(channel: BufferRef, name: string): Promise<string> {
    const { c } = this.hookChannel(channel, "/hook link");
    const h = c.hooks?.find((x) => x.name === name);
    if (!h) throw err("invalid", `invalid input: no webhook named ${name} here`);
    if (!h.link) throw err("not_permitted", `not permitted: the link for ${name} is on the device that made it`);
    return h.link;
  }

  async hookRemove(channel: BufferRef, name: string): Promise<void> {
    const { n, c } = this.hookChannel(channel, "remove a webhook");
    const h = c.hooks?.find((x) => x.name === name);
    if (!h) throw err("invalid", `invalid input: no webhook named ${name} here`);
    if (!h.mine) this.hookManager(channel, "remove a webhook");
    c.hooks = c.hooks!.filter((x) => x !== h);
    this.notice(channel, "==", `webhook ~${name} removed by ${n.dto.my_nick}`);
  }

  /** Core's `manageable`: a listed channel I'm in, and I created it or I'm an op. */
  private manageable(channel: BufferRef, what: string): { n: Net; c: MockChan; name: string } {
    if (channel.kind !== "channel") throw err("invalid", `invalid input: ${what} works in channels`);
    const n = this.net(channel.network);
    const c = this.chan(channel);
    if (!c || !c.joined) throw err("no_such_buffer", "no such buffer");
    if (c.closed) {
      throw err("not_permitted", `not permitted: ${this.shown(n, c)} is secret (not listed): secret channels can't be renamed, regrouped or opened yet`);
    }
    this.needOnline(what);
    if (!n.dto.i_am_op && !c.i_created) throw err("not_permitted", `not permitted: only ${c.name}'s creator or a network op can ${what}`);
    return { n, c, name: c.name };
  }

  async renameChannel(channel: BufferRef, newName: string): Promise<BufferRef> {
    const to = newName.startsWith("#") ? newName.toLowerCase() : `#${newName.toLowerCase()}`;
    if (!/^#[\p{L}\p{N}_-]{1,32}$/u.test(to)) throw err("invalid", `invalid input: bad channel name ${to}`);
    const { n, c, name } = this.manageable(channel, "rename it");
    if (to === name) throw err("invalid", `invalid input: it is already called ${to}`);
    if (n.channels.some((x) => x.name === to && !x.closed)) throw err("invalid", `invalid input: ${to} is already listed`);
    c.name = to;
    // A channel is its group: same buffer, new title (closed ones of that name keep their tags).
    const b = this.buf(channel);
    b.title = this.shown(n, c);
    this.emit({ type: "buffer_renamed", from: channel, to: { ...b } });
    this.notice(channel, "--", `${n.dto.my_nick} renamed ${name} to ${to}`);
    this.emit({ type: "directory_changed", network: n.dto.id });
    return channel;
  }

  async setChannelInviteOnly(channel: BufferRef, inviteOnly: boolean): Promise<void> {
    const { n, c, name } = this.manageable(channel, inviteOnly ? "make it invite-only" : "open it");
    if (c.invite_only === inviteOnly) {
      this.notice(channel, "--", `${name} is already ${inviteOnly ? "invite-only" : "open"}`);
      return;
    }
    c.invite_only = inviteOnly;
    this.buf(channel).invite_only = inviteOnly;
    this.notice(
      channel,
      "--",
      inviteOnly
        ? `${n.dto.my_nick} made ${name} invite-only (members /invite others)`
        : `${n.dto.my_nick} opened ${name}: anyone on the network can /join it`,
    );
    this.emit({ type: "directory_changed", network: n.dto.id });
  }

  async setChannelGroup(channel: BufferRef, group: string | null): Promise<void> {
    const g = (group ?? "").trim();
    if (g && (g.length > 32 || /[\p{Cc}\p{Cf}]/u.test(g))) throw err("invalid", `invalid input: invalid channel group "${g}"`);
    const { n, c, name } = this.manageable(channel, "change its group");
    if ((c.group ?? "") === g) return;
    c.group = g || null;
    this.buf(channel).group = g || null;
    this.relayout(n.dto.id);
    this.notice(channel, "--", g ? `${n.dto.my_nick} filed ${name} under ${g}` : `${n.dto.my_nick} took ${name} out of its group`);
    this.emit({ type: "directory_changed", network: n.dto.id });
  }

  async openQuery(network: string, nick: string): Promise<BufferRef> {
    const n = this.net(network);
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    if (m.is_me) throw err("invalid", "invalid input: that's you");
    const id: BufferRef = { kind: "query", network, peer: m.id };
    if (!this.bufs.has(bufferKey(id))) this.needOnline("opening a new query");
    this.openBuffer(id, m.nick, null, false);
    return id;
  }

  // ----- messages -----

  private sendLine(buffer: BufferRef, text: string, replyTo: string | null, kind: LineKindDto): string {
    if (buffer.kind === "status") throw err("invalid", "invalid input: can't send to status");
    if (buffer.kind === "network") throw err("invalid", "invalid input: this is the network buffer; pick a channel or query");
    this.buf(buffer);
    const n = this.net(buffer.network);
    const line = this.push(buffer, this.me(n), n.dto.my_nick, kind, text, replyTo);
    this.botReply(buffer, text, line);
    return line.id!;
  }

  async send(buffer: BufferRef, text: string, replyTo: string | null) {
    return this.sendLine(buffer, text, replyTo, "privmsg");
  }

  async sendAction(buffer: BufferRef, text: string, replyTo: string | null) {
    return this.sendLine(buffer, text, replyTo, "action");
  }

  async edit(buffer: BufferRef, target: string, text: string) {
    const l = this.lines.get(bufferKey(buffer))?.find((x) => x.id === target);
    if (!l) throw err("no_such_msgid", `no message matches "${target.slice(0, 6)}"`);
    if (!l.mine) throw err("not_permitted", "not permitted: you can only edit your own messages");
    l.text = text;
    l.edited = true;
    this.emit({ type: "line_updated", line: { ...l } });
  }

  async react(buffer: BufferRef, target: string, emoji: string, remove: boolean) {
    if (buffer.kind === "status") throw err("invalid", "invalid input: no reactions in status");
    const l = this.lines.get(bufferKey(buffer))?.find((x) => x.id === target);
    if (!l) throw err("no_such_msgid", `no message matches "${target.slice(0, 6)}"`);
    const me = this.net(buffer.network).dto.my_nick;
    let r = l.reactions.find((x) => x.emoji === emoji);
    if (remove) {
      if (r) r.nicks = r.nicks.filter((n) => n !== me);
      l.reactions = l.reactions.filter((x) => x.nicks.length > 0);
    } else {
      if (!r) l.reactions.push((r = { emoji, nicks: [] }));
      if (!r.nicks.includes(me)) r.nicks.push(me);
    }
    this.emit({ type: "line_updated", line: { ...l, reactions: l.reactions.map((x) => ({ ...x, nicks: [...x.nicks] })) } });
  }

  // ----- files -----

  /** Shared files' bytes, by msgid. */
  private files = new Map<string, Uint8Array>();
  /** What saveFile "wrote" (tests read it). */
  saved: string[] = [];

  async sendFile(buffer: BufferRef, name: string, bytes: Uint8Array, caption: string, replyTo: string | null) {
    if (buffer.kind === "status") throw err("invalid", "invalid input: can't send to status");
    this.buf(buffer);
    if (bytes.length > MAX_FILE_SIZE) throw err("invalid", "invalid input: file too large");
    this.needOnline("sending a file");
    const n = this.net(buffer.network);
    const clean = name.replace(/[/\\:]/g, "_").replace(/^\.+/, "").trim() || "file";
    const mime = mimeFor(clean);
    const file: FileDto = {
      name: clean,
      mime,
      size: bytes.length,
      cached: true,
      previewable: /^image\/(png|jpeg|gif|webp)$/.test(mime) && bytes.length <= 16 * 1024 * 1024,
      media: mediaKind(clean, mime),
      openable: openableName(clean),
    };
    const line = this.push(buffer, this.me(n), n.dto.my_nick, "privmsg", caption, replyTo, file);
    this.files.set(line.id!, bytes.slice());
    return line.id!;
  }

  private fileOf(buffer: BufferRef, id: string): Uint8Array {
    const l = this.lines.get(bufferKey(buffer))?.find((x) => x.id === id);
    const b = l?.file ? this.files.get(id) : undefined;
    if (!b) throw err("invalid", "invalid input: that message has no file");
    return b;
  }

  async filePreview(buffer: BufferRef, id: string) {
    const b = this.fileOf(buffer, id);
    if (!sniffImage(b)) throw err("not_image", "not an image that can be shown inline");
    return b.slice().buffer as ArrayBuffer;
  }

  async saveFile(buffer: BufferRef, id: string) {
    this.fileOf(buffer, id);
    const name = this.lines.get(bufferKey(buffer))!.find((x) => x.id === id)!.file!.name;
    let path = `/Users/mock/Downloads/${name}`;
    for (let i = 1; this.saved.includes(path); i++) path = `/Users/mock/Downloads/${name.replace(/(\.[^.]*)?$/, ` (${i})$1`)}`;
    this.saved.push(path);
    return path;
  }

  async revealFile(path: string) {
    if (!this.saved.includes(path)) throw err("invalid", "invalid input: only files saved from rainshadow can be shown");
  }

  /** How often each file's bytes were asked for (e2e: audio loads only on play). */
  fetches: Record<string, number> = {};

  async fileMedia(buffer: BufferRef, id: string) {
    const b = this.fileOf(buffer, id);
    this.fetches[id] = (this.fetches[id] ?? 0) + 1;
    if (!sniffAudio(b)) throw err("not_media", "not audio that can be played here");
    return b.slice().buffer as ArrayBuffer;
  }

  async filePdf(buffer: BufferRef, id: string) {
    const b = this.fileOf(buffer, id);
    this.fetches[id] = (this.fetches[id] ?? 0) + 1;
    if (b.length > 16 * 1024 * 1024 || !sniffPdf(b)) throw err("not_pdf", "not a PDF that can be previewed");
    return b.slice().buffer as ArrayBuffer;
  }

  /** What openFile "opened" (tests read it). */
  opened: string[] = [];

  async openFile(path: string) {
    if (!this.saved.includes(path)) throw err("invalid", "invalid input: only files saved from rainshadow can be opened");
    if (!openableName(path)) throw err("not_permitted", `not opened: rainshadow only opens documents, pictures, audio and video from others; it's saved, use Show in ${fileManager()}`);
    this.opened.push(path);
  }

  /** What openLink "opened" (tests read it). */
  linksOpened: string[] = [];

  async openLink(url: string) {
    if (!/^https?:\/\/\S+$/i.test(url)) throw err("invalid", "invalid input: only http and https links are opened");
    this.linksOpened.push(url);
  }

  // ----- local state -----

  async buffers() {
    return [...this.bufs.values()].map((b) => ({ ...b }));
  }

  async markRead(buffer: BufferRef) {
    const k = bufferKey(buffer);
    const b = this.bufs.get(k);
    if (b) {
      // C14: persisted read position; the previous one stays while unread lines were passed
      const n = this.lines.get(k)?.length ?? 0;
      if (b.unread > 0) b.read = { seq: n, at_ms: Date.now(), prev_seq: b.read.seq, prev_at_ms: b.read.at_ms };
      else b.read = { ...b.read, seq: n, at_ms: Date.now() };
      b.for_you = 0;
      b.unread = 0;
      b.mentions = 0;
      this.bufferUpdated(b);
    }
  }

  async markUnread(buffer: BufferRef, from: string): Promise<void> {
    const b = this.buf(buffer);
    const ls = this.lines.get(bufferKey(buffer)) ?? [];
    const i = ls.findIndex((l) => l.id === from);
    if (i < 0) throw err("no_such_msgid", `no message matches "${from.slice(0, 6)}"`);
    const after = ls.slice(i).filter((l) => !l.mine && l.kind !== "notice");
    b.unread = after.length;
    b.mentions = after.filter((l) => l.mentions_me).length;
    b.for_you = b.notify === "quiet" ? 0 : b.mentions;
    // C14: the read position moves back to that line
    b.read = { seq: ls[i]!.seq, at_ms: b.read.at_ms, prev_seq: b.read.prev_seq, prev_at_ms: b.read.prev_at_ms };
    this.bufferUpdated(b);
  }

  async names(buffer: BufferRef): Promise<MemberDto[]> {
    if (buffer.kind === "status") throw err("invalid", "invalid input: no names in status");
    const n = this.net(buffer.network);
    const out = (ms: MemberDto[]) => ms.map((m) => this.memberExtra(n, m));
    if (buffer.kind === "query") return out(n.members.filter((m) => m.is_me || m.id === buffer.peer));
    if (buffer.kind === "channel") {
      const c = this.chan(buffer);
      if (c?.members) return out(n.members.filter((m) => c.members!.includes(m.id)));
      return out(n.members.slice(0, Math.max(1, c?.member_count ?? n.members.length)));
    }
    return out(n.members);
  }

  async whois(network: string, nick: string) {
    const m = this.net(network).members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    return m;
  }

  async history(buffer: BufferRef, limit: number) {
    const ls = this.lines.get(bufferKey(buffer));
    if (!ls) throw err("no_such_buffer", "no such buffer");
    return ls.slice(-limit).map((l) => ({ ...l }));
  }

  async historyBefore(buffer: BufferRef, before: number | null, limit: number): Promise<HistoryPageDto> {
    const ls = this.lines.get(bufferKey(buffer));
    if (!ls) throw err("no_such_buffer", "no such buffer");
    const older = before === null ? ls : ls.filter((l) => l.seq < before);
    const page = older.slice(-limit);
    const more = older.length > page.length;
    return { lines: page.map((l) => ({ ...l })), before: more && page[0] ? page[0].seq : null };
  }

  async search(query: string, buffer: BufferRef | null, limit: number): Promise<ChatLineDto[]> {
    const q = query.toLowerCase().trim();
    if (!q) throw err("invalid", "invalid input: empty search");
    const keys = buffer ? [bufferKey(buffer)] : [...this.lines.keys()];
    const hits: ChatLineDto[] = [];
    for (const k of keys) {
      for (const l of this.lines.get(k) ?? []) {
        if (l.kind !== "notice" && l.text.toLowerCase().includes(q)) hits.push({ ...l });
      }
    }
    return hits.sort((a, b) => b.ts_ms - a.ts_ms).slice(0, limit);
  }

  async thread(buffer: BufferRef, root: string) {
    const ls = this.lines.get(bufferKey(buffer)) ?? [];
    const ids = new Set([root]);
    const out: ChatLineDto[] = [];
    for (const l of ls) {
      if ((l.id && ids.has(l.id)) || (l.reply_to && ids.has(l.reply_to))) {
        if (l.id) ids.add(l.id);
        out.push({ ...l });
      }
    }
    if (out.length === 0) throw err("no_such_msgid", `no message matches "${root.slice(0, 6)}"`);
    return out;
  }

  async resolveMsgid(buffer: BufferRef, prefix: string) {
    if (prefix.length < 4) throw err("invalid", "invalid input: msgid prefix needs at least 4 hex chars");
    const hits = (this.lines.get(bufferKey(buffer)) ?? []).filter((l) => l.id?.startsWith(prefix.toLowerCase()));
    if (hits.length === 0) throw err("no_such_msgid", `no message matches "${prefix}"`);
    if (hits.length > 1) throw err("ambiguous_msgid", `message id prefix "${prefix}" is ambiguous`);
    return hits[0]!.id!;
  }

  // ----- dev mode (SPEC §10.1) -----

  /** A fake ID that stays the same for the same `key` (so the panel doesn't flicker). */
  private devId(key: string, make: () => string): string {
    let v = this.devIds.get(key);
    if (!v) this.devIds.set(key, (v = make()));
    return v;
  }

  private devMailbox(key: string, cursor: number): DevMailboxDto {
    return { inner: this.devId(`${key}/in`, () => b64(43)), stored: this.devId(`${key}/st`, () => b64(43)), cursor };
  }

  async devInfo(network: string): Promise<DevNetworkDto> {
    const n = this.net(network);
    const me = this.me(n);
    const g = n.generation;
    const memberHex = (m: MemberDto) => this.devId(`member/${m.id}`, () => hex(32));
    const groups = [...this.bufs.values()]
      .filter((b) => (b.id.kind === "channel" || b.id.kind === "query") && b.id.network === network)
      .map((b) => {
        const k = bufferKey(b.id);
        const c = this.chan(b.id);
        const epoch = (c?.member_count ?? 2) + n.generation;
        return {
          buffer: b.id,
          title: b.title,
          kind: b.id.kind === "query" ? "query" : c?.closed ? "secret channel" : "channel",
          group_id: c?.gid ?? this.devId(`gid/${k}`, () => hex(32)),
          epoch,
          members: b.id.kind === "query" ? 2 : (c?.member_count ?? 1),
          mailbox: this.devMailbox(`${k}/e${epoch}`, (this.lines.get(k)?.length ?? 0) + 1),
          prev_mailbox: epoch > 1 ? this.devMailbox(`${k}/e${epoch - 1}`, 2) : null,
          join_slot: b.id.kind === "channel" && c && !c.closed && !c.invite_only ? this.devMailbox(`${k}/slot/g${g}`, 1) : null,
        };
      });
    return {
      network_id: network,
      name: n.dto.name,
      server_url: n.dto.server_url,
      server_network: this.devId(`srvnet/${network}`, () => b64(22)),
      generation: g,
      epoch: n.epoch,
      my_member: memberHex(me),
      my_fingerprint: me.fingerprint,
      write_key_id: this.devId(`wk/${network}/g${g}`, () => hex(16)),
      key_registered: true,
      network_mailbox: this.devMailbox(`net/${network}/e${n.epoch}`, 3),
      prev_network_mailbox: n.epoch > 1 ? this.devMailbox(`net/${network}/e${n.epoch - 1}`, 5) : null,
      welcome_inbox: this.devMailbox(`welcome/${network}/g${g}`, 0),
      prev_welcome_inbox: g > 0 ? this.devMailbox(`welcome/${network}/g${g - 1}`, 1) : null,
      kp_store: this.devMailbox(`kp/${network}/g${g}`, 0),
      invites: n.invites
        .filter((i) => !i.used)
        .map((i) => ({ id: i.id, mailbox: this.devId(`inv/${i.id}`, () => b64(43)), created_ms: i.created_ms, expires_ms: i.created_ms + 7 * 86_400_000 })),
      // One row per leaf, like the core: my other devices share my member ID.
      members: n.members.flatMap((m) => {
        const row = { member: memberHex(m), nick: m.nick, fingerprint: m.fingerprint, op: m.op, me: m.is_me };
        return m.is_me ? [row, ...this.otherDevices.map((d) => ({ ...row, fingerprint: d.fingerprint }))] : [row];
      }),
      groups,
    };
  }

  async devCheckKey(network: string): Promise<KeyStatusDto> {
    this.net(network);
    this.needOnline("checking the write key");
    return { valid: true, expires_in: null };
  }

  // ----- phase R (REDESIGN §11, C14–C21; fe-shell). Local-only state, like core's. -----

  /** C17: highlight words per network. */
  private highlightWords = new Map<string, string[]>();
  /** C18: `<network>/<member>` → the fingerprint compared, and when. */
  private marks = new Map<string, { nick: string; fp: string; ms: number }>();
  /** C15: followed thread roots per buffer key; unseen replies per `<key>#<root>`. */
  private followed = new Map<string, Set<string>>();
  private unseenReplies = new Map<string, string[]>();
  /** Extra fields for the next pushed line (C16: `change`). */
  private nextExtra: Partial<ChatLineDto> | null = null;

  private comparedOf(n: Net, m: MemberDto): ComparedDto {
    const c = this.marks.get(`${n.dto.id}/${m.id}`);
    if (!c) return { state: "never" };
    return c.fp === m.fingerprint ? { state: "yes", at_ms: c.ms } : { state: "key_changed", at_ms: c.ms };
  }

  private memberExtra(n: Net, m: MemberDto): MemberDto {
    return { ...m, compared: m.is_me ? { state: "never" } : this.comparedOf(n, m) };
  }

  private rootOf(ls: ChatLineDto[], id: string): string {
    let root = id;
    for (let i = 0; i < 64; i++) {
      const p = ls.find((x) => x.id === root)?.reply_to;
      if (!p) break;
      root = p;
    }
    return root;
  }

  /** C15: auto-follow what I start or reply to; collect unseen replies in followed threads.
   *  True when this line is a new reply in a thread I follow. */
  private trackFollow(k: string, line: ChatLineDto, ls: ChatLineDto[]): boolean {
    if (!line.reply_to) return false;
    const root = this.rootOf(ls, line.reply_to);
    const set = this.followed.get(k) ?? new Set<string>();
    if (line.mine || ls.find((x) => x.id === root)?.mine) {
      set.add(root);
      this.followed.set(k, set);
    }
    if (line.mine || !set.has(root) || !line.id) return false;
    const rk = `${k}#${root}`;
    this.unseenReplies.set(rk, [...(this.unseenReplies.get(rk) ?? []), line.id]);
    return true;
  }

  private summary(b: BufferRef, root: string): ThreadSummaryDto {
    const k = bufferKey(b);
    const ls = this.lines.get(k) ?? [];
    const replies = ls.filter((l) => l.id !== root && l.reply_to && this.rootOf(ls, l.reply_to) === root);
    return {
      buffer: b,
      root,
      replies: replies.length,
      repliers: [...new Set(replies.map((l) => l.nick))],
      last_reply_ms: replies.at(-1)?.ts_ms ?? 0,
      new_replies: (this.unseenReplies.get(`${k}#${root}`) ?? []).length,
      following: this.followed.get(k)?.has(root) ?? false,
    };
  }

  /** The followed thread in #general (nav mockup: "1 new reply in a thread you follow"). */
  private seedPhaseR(general: BufferRef, berry: MemberDto) {
    const k = bufferKey(general);
    const root = this.lines.get(k)!.find((l) => /stale join slot/.test(l.text));
    if (!root?.id) return;
    this.followed.set(k, new Set([root.id]));
    this.push(general, berry, "blackberry", "privmsg", "reproduced with two clients: the slot is republished one epoch late. want to pair on it?", root.id);
  }

  /** Lines after a buffer's read position, as core's `since`. */
  private sinceDto(b: BufferDto, sinceSeq: number | null, limit: number): BufferCatchUpDto {
    const ls = this.lines.get(bufferKey(b.id)) ?? [];
    const from = sinceSeq ?? b.read.seq;
    const after = ls.filter((l) => l.seq >= from);
    const lines = b.notify === "quiet" && sinceSeq === null ? [] : after.slice(-limit);
    return {
      buffer: { ...b },
      since_seq: from,
      since_ms: sinceSeq === null ? b.read.at_ms : (ls[from]?.ts_ms ?? 0),
      new_lines: after.filter((l) => !l.mine && l.kind !== "notice").length,
      lines: lines.map((l) => ({ ...l })),
      more: after.length > lines.length,
    };
  }

  async catchUp(limit: number): Promise<CatchUpDto> {
    const buffers: BufferCatchUpDto[] = [];
    const forYou: CatchUpDto["for_you"] = [];
    for (const [k, b] of this.bufs) {
      const ls = this.lines.get(k) ?? [];
      const after = ls.filter((l) => l.seq >= b.read.seq);
      if (after.some((l) => !l.mine)) buffers.push(this.sinceDto(b, null, limit));
      if (b.id.kind === "status" || b.id.kind === "network" || b.notify === "quiet") continue;
      const net = this.nets.get(b.id.network);
      for (const l of after) {
        if (l.mine || l.kind === "notice") continue;
        const parent = l.reply_to ? ls.find((p) => p.id === l.reply_to) : undefined;
        const word = (this.highlightWords.get(b.id.network) ?? []).find((w) => mentionRe(w).test(l.text));
        const myNick = net?.dto.my_nick;
        if (b.id.kind === "query") forYou.push({ line: { ...l }, reason: { kind: "direct" } });
        else if (myNick && mentionRe(myNick).test(l.text)) forYou.push({ line: { ...l }, reason: { kind: "mention" } });
        else if (word) forYou.push({ line: { ...l }, reason: { kind: "highlight", word } });
        else if (parent?.mine) forYou.push({ line: { ...l }, reason: { kind: "reply_to_me" } });
      }
      for (const root of this.followed.get(k) ?? []) {
        for (const id of this.unseenReplies.get(`${k}#${root}`) ?? []) {
          const l = ls.find((x) => x.id === id);
          if (l && !forYou.some((f) => f.line.id === id)) forYou.push({ line: { ...l }, reason: { kind: "followed_thread", root } });
        }
      }
    }
    buffers.sort((a, b) => b.buffer.last_activity_ms - a.buffer.last_activity_ms);
    forYou.sort((a, b) => b.line.ts_ms - a.line.ts_ms);
    return { buffers, for_you: forYou };
  }

  async since(buffer: BufferRef, sinceSeq: number | null, limit: number): Promise<BufferCatchUpDto> {
    return this.sinceDto(this.buf(buffer), sinceSeq, limit);
  }

  async markAllRead(network: string | null): Promise<void> {
    for (const b of [...this.bufs.values()]) {
      if (network !== null && (b.id.kind === "status" || b.id.network !== network)) continue;
      await this.markRead(b.id);
      const k = bufferKey(b.id);
      for (const root of this.followed.get(k) ?? []) this.unseenReplies.delete(`${k}#${root}`);
    }
  }

  async followThread(buffer: BufferRef, msg: string): Promise<ThreadSummaryDto> {
    const k = bufferKey(buffer);
    if (!this.lines.get(k)?.some((l) => l.id === msg)) throw err("no_such_msgid", `no message matches "${msg.slice(0, 6)}"`);
    const set = this.followed.get(k) ?? new Set<string>();
    set.add(msg);
    this.followed.set(k, set);
    const s = this.summary(buffer, msg);
    this.emit({ type: "thread_updated", thread: s });
    return s;
  }

  async unfollowThread(buffer: BufferRef, msg: string): Promise<ThreadSummaryDto> {
    const k = bufferKey(buffer);
    this.followed.get(k)?.delete(msg);
    this.unseenReplies.delete(`${k}#${msg}`);
    const s = this.summary(buffer, msg);
    this.emit({ type: "thread_updated", thread: s });
    return s;
  }

  async markThreadRead(buffer: BufferRef, msg: string): Promise<void> {
    const k = bufferKey(buffer);
    if (!this.unseenReplies.delete(`${k}#${msg}`)) return;
    const b = this.bufs.get(k);
    if (b) {
      b.for_you = Math.max(0, b.for_you - 1);
      this.bufferUpdated(b);
    }
    this.emit({ type: "thread_updated", thread: this.summary(buffer, msg) });
  }

  async threadSummaries(buffer: BufferRef): Promise<ThreadSummaryDto[]> {
    const ls = this.lines.get(bufferKey(buffer)) ?? [];
    return ls.filter((l) => l.id && !l.reply_to && l.reply_count > 0).map((l) => this.summary(buffer, l.id!));
  }

  async threadSummary(buffer: BufferRef, msg: string): Promise<ThreadSummaryDto> {
    return this.summary(buffer, msg);
  }

  async followedThreads(): Promise<ThreadSummaryDto[]> {
    const out: ThreadSummaryDto[] = [];
    for (const [k, roots] of this.followed) {
      const b = this.bufs.get(k);
      if (b) for (const root of roots) out.push(this.summary(b.id, root));
    }
    return out;
  }

  async setNotify(buffer: BufferRef, level: NotifyLevelDto): Promise<void> {
    const b = this.buf(buffer);
    b.notify = level;
    if (level === "quiet") b.for_you = 0;
    this.bufferUpdated(b);
  }

  async addHighlight(network: string, word: string): Promise<string[]> {
    this.net(network);
    const w = word.trim();
    if (!w) throw err("invalid", "invalid input: a highlight needs a word");
    const cur = this.highlightWords.get(network) ?? [];
    const ws = cur.some((x) => x.toLowerCase() === w.toLowerCase()) ? cur : [...cur, w];
    this.highlightWords.set(network, ws);
    return [...ws];
  }

  async removeHighlight(network: string, word: string): Promise<string[]> {
    this.net(network);
    const ws = (this.highlightWords.get(network) ?? []).filter((x) => x.toLowerCase() !== word.trim().toLowerCase());
    this.highlightWords.set(network, ws);
    return [...ws];
  }

  async highlights(network: string): Promise<string[]> {
    this.net(network);
    return [...(this.highlightWords.get(network) ?? [])];
  }

  async markCompared(network: string, nick: string): Promise<MemberDto> {
    const n = this.net(network);
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    if (m.is_me) throw err("invalid", "invalid input: that's you");
    this.marks.set(`${network}/${m.id}`, { nick, fp: m.fingerprint, ms: Date.now() });
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
    return this.memberExtra(n, m);
  }

  async unmarkCompared(network: string, nick: string): Promise<void> {
    const n = this.net(network);
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    this.marks.delete(`${network}/${m.id}`);
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
  }

  async comparedMarks(network: string): Promise<ComparedMarkDto[]> {
    return [...this.marks.entries()]
      .filter(([k]) => k.startsWith(`${network}/`))
      .map(([k, c]) => ({ network, member: k.slice(network.length + 1), nick: c.nick, fingerprint: c.fp, at_ms: c.ms }));
  }

  /** Test/dev hook (C18): someone's key changes (a new device, or someone else). */
  changeKey(network: string, nick: string): void {
    const n = this.net(network);
    const m = n.members.find((x) => x.nick === nick);
    if (!m) return;
    m.fingerprint = fp();
    const c = this.marks.get(`${network}/${m.id}`);
    if (c) this.emit({ type: "compared_key_changed", network, member: m.id, nick, compared_ms: c.ms });
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
    for (const ch of n.channels.filter((x) => x.joined)) this.emit({ type: "members_changed", buffer: this.chanRef(network, ch) });
  }

  async createInviteWithNote(network: string, note: string | null): Promise<string> {
    return this.createInvite(network, note);
  }

  async messagePath(buffer: BufferRef, id: string): Promise<MessagePathDto> {
    const l = this.lines.get(bufferKey(buffer))?.find((x) => x.id === id);
    if (!l) throw err("no_such_msgid", `no message matches "${id.slice(0, 6)}"`);
    if (buffer.kind === "status") throw err("invalid", "invalid input: no path in status");
    const n = this.net(buffer.network);
    const ttl = this.servers_.find((x) => x.url === n.dto.server_url)?.ttl_secs ?? 14 * 86400;
    const members = await this.names(buffer);
    return {
      id,
      buffer,
      mine: l.mine,
      state: l.state,
      failure: l.failure,
      written_ms: l.ts_ms,
      sent_ms: l.mine && l.state === "sent" ? l.ts_ms + 800 : null,
      server_url: n.dto.server_url,
      ttl_secs: ttl,
      held_until_ms: l.ts_ms + ttl * 1000,
      // The mock keeps no seams: everyone there now, as if recorded when it was sealed.
      sealed_for:
        l.state === "sent"
          ? { how: "recorded", names: members.filter((m) => !m.is_me).map((m) => m.nick).sort(), changes: 0 }
          : { how: "not_sealed", names: [], changes: 0 },
    };
  }
}

// ----- approximate slash-command parser (the real one is rainshadow-commands, in Rust) -----

const MOCK_HELP: Array<[string, string]> = [
  ["server", "/server list   (servers come with creation and invite links)"],
  ["network", "/network create [<creation link>] <name> [nick] | invite [note] | join [<link>] <nick> | recover [<link>] <nick> [--key <recovery key>] | kick <nick> [reason] | list | leave [--key <key>] | pending | cancel <id> | invites | revoke <id>"],
  ["recovery", "/recovery setup | status | gating on|off [--key <key>] | link <nick> | rotate [--key <old key>] | forget   (a key shown once that takes your identity back if every device is lost or one is stolen)"],
  ["nick", "/nick <nick>"],
  ["avatar", "/avatar <path> | clear   (your picture beside your nick, on every network: PNG, JPEG, GIF or WebP, shrunk to a small square)"],
  ["join", "/join #chan [secret]   (secret: not listed; members invite others; shown as #chan~tag; +s works too)"],
  ["invite", "/invite <nick> [#chan]"],
  ["kick", "/kick <nick> [#chan] [reason]"],
  ["part", "/part [reason]"],
  ["topic", "/topic [text]"],
  ["rename", "/rename #newname   (listed channels; creator or op)"],
  ["mode", "/mode [invite|open]   (invite: listed, but only members can add people)"],
  ["group", "/group [name]   (file this channel under a sidebar group; creator or op)"],
  ["ungroup", "/ungroup"],
  ["move", "/move up|down   (this channel, or in a network buffer the network, in my sidebar)"],
  ["section", "/section [name] | up | down | rename <name>   (my own sidebar sections; only I see them)"],
  ["layout", "/layout reset   (back to the shared groups in this network)"],
  ["list", "/list"],
  ["names", "/names"],
  ["whois", "/whois <nick>"],
  ["query", "/query <nick>"],
  ["msg", "/msg <nick|#chan> <text>"],
  ["me", "/me <text>"],
  ["reply", "/reply <msgid-prefix> <text>"],
  ["thread", "/thread <msgid-prefix>"],
  ["edit", "/edit <msgid-prefix> <text>"],
  ["react", "/react <msgid-prefix> <emoji>"],
  ["attach", "/attach <path> [caption]   (share a file, up to 64 MB)"],
  ["save", "/save [msgid-prefix] [path]   (save a shared file; default ~/Downloads; no id: the selected or latest file)"],
  ["open", "/open [msgid-prefix]   (save a shared file, then open it)"],
  ["unread", "/unread <msgid-prefix>"],
  ["search", "/search <text>"],
  ["op", "/op <nick>"],
  ["deop", "/deop <nick>"],
  ["buffer", "/buffer <n>"],
  ["close", "/close"],
  ["poll", "/poll"],
  ["ids", "/ids"],
  ["dev", "/dev [on|off]   dev mode: IDs, epochs, generations, fingerprints"],
  ["help", "/help [command]"],
  ["quit", "/quit"],
];

function chan(s: string): string {
  const t = s.trim().toLowerCase();
  return t.startsWith("#") ? t : `#${t}`;
}

/** Port of rainshadow-commands `path_word`: quoted, or `\x` escapes; null if none/unclosed. */
function pathWord(s: string): [string, string] | null {
  s = s.trimStart();
  if (!s) return null;
  const q = s[0]!;
  if (q === '"' || q === "'") {
    const end = s.indexOf(q, 1);
    if (end < 0 || end === 1) return null;
    return [s.slice(1, end), s.slice(end + 1).trimStart()];
  }
  let out = "";
  for (let i = 0; i < s.length; i++) {
    const c = s[i]!;
    if (c === "\\" && i + 1 < s.length) out += s[++i];
    else if (c === "\\") continue;
    else if (/\s/.test(c)) return [out, s.slice(i).trimStart()];
    else out += c;
  }
  return [out, ""];
}

/** `--key <recovery key>` at the end of a command's arguments (rainshadow-commands `split_key`):
 *  [the rest, the key]; the key is `null` when absent and `""` when `--key` has nothing after it. */
function splitKey(args: string): [string, string | null] {
  const a = args.trim();
  const i = a.lastIndexOf("--key");
  if (i < 0) return [a, null];
  return [a.slice(0, i).trim(), a.slice(i + 5).trim()];
}

export function parseMock(input: string): Command {
  const line = input.replace(/[\r\n]+$/, "");
  if (!line.trim()) throw err("empty", "");
  if (!line.startsWith("/")) return { kind: "say", args: line };
  if (line.startsWith("//")) return { kind: "say", args: line.slice(1) };
  const [rawName = ""] = line.slice(1).split(/\s+/);
  const name = rawName.toLowerCase();
  const args = line.slice(1 + rawName.length).trim();
  const usage = () => err("usage", `usage: ${MOCK_HELP.find(([n]) => n === name)?.[1] ?? `unknown command /${name} (try /help)`}`);
  const one = () => {
    if (!args || /\s/.test(args)) throw usage();
    return args;
  };
  const two = () => {
    const m = /^(\S+)\s+(.+)$/.exec(args);
    if (!m) throw usage();
    return [m[1]!, m[2]!] as const;
  };
  switch (name) {
    case "me":
      if (!args) throw usage();
      return { kind: "me", args };
    case "join": {
      const [c, mode = "", extra] = args.split(/\s+/).filter(Boolean);
      if (!c || extra !== undefined || !["", "open", "secret", "+s", "closed", "+i"].includes(mode)) throw usage();
      // `closed` and `+i` are the old names for secret, still accepted.
      return { kind: "join", args: { channel: chan(c), closed: mode !== "" && mode !== "open" } };
    }
    case "part":
      return { kind: "part", args: args || null };
    case "topic":
      return { kind: "topic", args: args || null };
    case "rename":
      return { kind: "rename", args: chan(one()) };
    case "mode": {
      const m = args.toLowerCase();
      if (m === "") return { kind: "mode", args: null };
      if (m === "invite" || m === "invite-only") return { kind: "mode", args: true };
      if (m === "open") return { kind: "mode", args: false };
      throw usage();
    }
    case "group":
      return { kind: "group", args: args || null };
    case "ungroup":
      return { kind: "ungroup" };
    case "move":
      if (args === "up" || args === "down") return { kind: "move", args: args === "up" };
      throw usage();
    case "section": {
      if (args === "up" || args === "down") return { kind: "section_move", args: args === "up" };
      const m = /^rename(?:\s+(.*))?$/.exec(args);
      if (m) {
        if (!m[1]?.trim()) throw usage();
        return { kind: "section_rename", args: m[1].trim() };
      }
      return { kind: "section", args: args || null };
    }
    case "layout":
      if (args === "reset") return { kind: "layout_reset" };
      throw usage();
    case "nick":
      return { kind: "nick", args: one() };
    case "avatar": {
      if (args === "clear" || args === "none") return { kind: "avatar", args: null };
      const p = pathWord(args);
      if (!p || p[1]) throw usage();
      return { kind: "avatar", args: p[0] };
    }
    case "query":
      return { kind: "query", args: one() };
    case "whois":
      return { kind: "whois", args: one() };
    case "op":
      return { kind: "op", args: one() };
    case "deop":
      return { kind: "deop", args: one() };
    case "thread":
      return { kind: "thread", args: one() };
    case "unread":
      return { kind: "mark_unread", args: one() };
    case "search":
    case "find":
      if (!args) throw usage();
      return { kind: "search", args };
    case "kick": {
      const m = /^(\S+)(?:\s+(#\S+))?(?:\s+(.+))?$/.exec(args);
      if (!m) throw usage();
      return { kind: "kick", args: { nick: m[1]!, channel: m[2] ? chan(m[2]) : null, reason: m[3] ?? null } };
    }
    case "list":
      return { kind: "list" };
    case "names":
      return { kind: "names" };
    case "msg": {
      const [target, text] = two();
      return { kind: "msg", args: { target, text } };
    }
    case "reply": {
      const [prefix, text] = two();
      return { kind: "reply", args: { prefix, text } };
    }
    case "edit": {
      const [prefix, text] = two();
      return { kind: "edit", args: { prefix, text } };
    }
    case "react": {
      const [prefix, emoji] = two();
      return { kind: "react", args: { prefix, emoji } };
    }
    case "attach":
    case "upload": {
      const p = pathWord(args);
      if (!p) throw usage();
      return { kind: "attach", args: { path: p[0], caption: p[1].trim() || null } };
    }
    case "save": {
      const m = /^(\S*)\s*(.*)$/.exec(args.trim())!;
      if (!m[1]) return { kind: "save", args: { prefix: null, path: null } };
      if (m[1].length >= 4 && /^[0-9a-f]+$/i.test(m[1])) {
        let path: string | null = null;
        if (m[2]!.trim()) {
          const p = pathWord(m[2]!);
          if (!p || p[1]) throw usage();
          path = p[0];
        }
        return { kind: "save", args: { prefix: m[1].toLowerCase(), path } };
      }
      // No id, just a path: only if it looks like one, so a mistyped id isn't a file name.
      const p = pathWord(args);
      if (!p || p[1] || !/^[~./]/.test(p[0])) throw usage();
      return { kind: "save", args: { prefix: null, path: p[0] } };
    }
    case "open": {
      const w = args.trim();
      if (!w) return { kind: "open", args: null };
      if (/\s/.test(w) || w.length < 4 || !/^[0-9a-f]+$/i.test(w)) throw usage();
      return { kind: "open", args: w.toLowerCase() };
    }
    case "invite": {
      const [nick, c] = args.split(/\s+/);
      if (!nick) throw usage();
      return { kind: "invite", args: { nick, channel: c ? chan(c) : null } };
    }
    case "help":
      return { kind: "help", args: args || null };
    case "close":
      return { kind: "close" };
    case "poll":
      return { kind: "poll" };
    case "ids":
      return { kind: "ids" };
    case "dev": {
      const a = args.toLowerCase();
      if (a === "") return { kind: "dev", args: null };
      if (a === "on" || a === "off") return { kind: "dev", args: a === "on" };
      throw usage();
    }
    case "quit":
      return { kind: "quit" };
    // phase R (REDESIGN §12)
    case "catchup":
    case "catch-up":
      if (args) throw usage();
      return { kind: "catch_up" };
    case "done":
      if (/\s/.test(args)) throw usage();
      return { kind: "done", args: args || null };
    case "follow":
    case "unfollow":
      if (args && !/^[0-9a-f]+$/i.test(args)) throw usage();
      return { kind: name, args: args ? args.toLowerCase() : null };
    case "notify": {
      const a = args.toLowerCase();
      if (a === "") return { kind: "notify", args: null };
      if (a === "all" || a === "you" || a === "quiet") return { kind: "notify", args: a };
      throw usage();
    }
    case "highlight":
    case "hl": {
      const [sub = "", ...r] = args.split(/\s+/).filter(Boolean);
      if ((sub === "" || sub === "list") && r.length === 0) return { kind: "highlight_list" };
      const w = r.join(" ");
      if (sub === "add" && w) return { kind: "highlight_add", args: w };
      if ((sub === "del" || sub === "rm" || sub === "remove") && w) return { kind: "highlight_del", args: w };
      throw usage();
    }
    case "verify":
    case "unverify":
      return { kind: name, args: one() };
    case "why":
      return { kind: "why", args: one() };
    case "privacy": {
      const a = args.toLowerCase();
      if (a === "") return { kind: "privacy", args: null };
      if (a === "server" || a === "network" || a === "here") return { kind: "privacy", args: a };
      throw usage();
    }
    case "next":
      return { kind: "next" };
    case "back":
      return { kind: "back" };
    case "buffer": {
      const n = Number(one());
      if (!Number.isInteger(n) || n < 1) throw usage();
      return { kind: "buffer", args: n };
    }
    case "network": {
      const [sub = "", ...r] = args.split(/\s+/);
      if (sub === "invite" && r.length === 0) return { kind: "network_invite" };
      if (sub === "invite") return { kind: "network_invite_note", args: args.slice(args.indexOf("invite") + 6).trim() };
      if ((sub === "list" || sub === "") && r.length === 0) return { kind: "network_list" };
      if (sub === "leave" || sub === "part") {
        const [rest, key] = splitKey(args.slice(sub.length));
        if (rest !== "" || key === "") throw usage();
        return { kind: "network_leave", args: { key } };
      }
      if (sub === "recover") {
        const [rest, key] = splitKey(args.slice(sub.length));
        if (key === "") throw usage();
        const words = rest.split(/\s+/).filter(Boolean);
        const nick = words.pop() ?? "";
        const link = words.join(" ");
        if (!nick || nick.includes("rainshadow://")) throw usage();
        if (link && !link.includes("rainshadow://")) throw usage();
        return { kind: "network_recover", args: { link: link || null, nick, key } };
      }
      if (sub === "pending" && r.length === 0) return { kind: "network_pending" };
      if (sub === "invites" && r.length === 0) return { kind: "network_invites" };
      if (sub === "cancel" && r.length === 1) return { kind: "network_cancel", args: r[0]! };
      if (sub === "revoke" && r.length === 1) return { kind: "network_revoke", args: r[0]! };
      if (sub === "create" && r[0]) {
        const link = r[0].startsWith("rainshadow://") ? r.shift()! : null;
        if (!r[0] || r[0].includes("rainshadow://")) throw usage();
        return { kind: "network_create", args: { link, name: r[0], nick: r[1] ?? null } };
      }
      if (sub === "kick" && r[0]) {
        const m = /^\S+\s+(\S+)(?:\s+(.+))?$/.exec(args);
        return { kind: "network_kick", args: { nick: m![1]!, reason: m![2] ?? null } };
      }
      if (sub === "join" && r.length >= 1) {
        const nick = r[r.length - 1]!;
        const link = r.slice(0, -1).join(" ");
        if (nick.includes("rainshadow://")) throw usage();
        if (link && !link.includes("rainshadow://")) throw usage();
        return { kind: "network_join", args: { link: link || null, nick } };
      }
      throw usage();
    }
    case "device":
    case "devices": {
      const [sub = ""] = args.split(/\s+/);
      const rest = args.slice(sub.length).trim();
      if (sub === "link" && !rest) return { kind: "device_link" };
      if ((sub === "list" || sub === "") && !rest) return { kind: "device_list" };
      if (sub === "add" && !rest) return { kind: "device_add", args: null };
      if (sub === "add" && rest.includes("rainshadow://")) return { kind: "device_add", args: rest };
      if (sub === "remove") {
        const [target, key] = splitKey(rest);
        if (!target || key === "") throw usage();
        return { kind: "device_remove", args: { target, key } };
      }
      if (sub === "name" && rest) return { kind: "device_name", args: rest };
      if (sub === "history" && !rest) return { kind: "device_history", args: 30 };
      if (sub === "history" && /^\d+$/.test(rest) && +rest >= 1 && +rest <= 3650) return { kind: "device_history", args: +rest };
      throw usage();
    }
    case "hook":
    case "hooks":
    case "webhook": {
      const [sub = ""] = args.split(/\s+/);
      const rest = args.slice(sub.length).trim();
      const one = rest && !/\s/.test(rest) ? rest : null;
      const s = sub.toLowerCase();
      if ((s === "" || s === "list") && !rest) return { kind: "hook_list" };
      if (s === "add" && one) return { kind: "hook_add", args: one };
      if ((s === "link" || s === "url") && one) return { kind: "hook_link", args: one };
      if ((s === "remove" || s === "rm" || s === "del") && one) return { kind: "hook_remove", args: one };
      throw usage();
    }
    case "recovery": {
      const [sub = ""] = args.split(/\s+/);
      const rest = args.slice(sub.length).trim();
      if (sub === "setup" && !rest) return { kind: "recovery_setup" };
      if ((sub === "status" || sub === "") && !rest) return { kind: "recovery_status" };
      if (sub === "forget" && !rest) return { kind: "recovery_forget" };
      if (sub === "link" && rest && !/\s/.test(rest)) return { kind: "recovery_link", args: rest };
      if (sub === "gating") {
        const [on, key] = splitKey(rest);
        if (key === "" || !["on", "yes", "off", "no"].includes(on)) throw usage();
        return { kind: "recovery_gating", args: { on: on === "on" || on === "yes", key } };
      }
      if (sub === "rotate") {
        const [r, key] = splitKey(rest);
        if (r !== "" || key === "") throw usage();
        return { kind: "recovery_rotate", args: { key } };
      }
      throw usage();
    }
    case "server": {
      const [sub = "", ...r] = args.split(/\s+/);
      if (sub === "add") {
        throw err("usage", "servers aren't added by hand anymore: create a network with a creation link from the server's owner (/network create <link> <name>), or join one with an invite link (/network join <link> <nick>)");
      }
      if ((sub === "list" || sub === "") && r.length === 0) return { kind: "server_list" };
      const [from, to, flag] = r;
      if (sub === "move" && from && to && (r.length === 2 || (r.length === 3 && flag === "--force"))) {
        return { kind: "server_move", args: { from, to, force: r.length === 3 } };
      }
      throw usage();
    }
    default:
      throw usage();
  }
}
