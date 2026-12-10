// The frontend's view of rainshadow: one interface, two implementations.
//
// * TauriBackend – the real app: `invoke` into src-tauri/src/bridge.rs, events on
//   "rainshadow://event". Keys and MLS state never reach JS.
// * MockBackend  – canned networks and bots for `pnpm dev` in a plain browser and for
//   Playwright tests. Same semantics as the TUI's FakeBackend.
//
// Method names and arguments mirror the bridge commands 1:1 (GUI.md §7). Errors reject
// with an ErrorDto ({ kind, message }).

import type {
  AppEventDto,
  AppInfoDto,
  BufferDto,
  BufferRef,
  ChannelDto,
  ChatLineDto,
  Command,
  ConnectivityDto,
  DevNetworkDto,
  EncryptionDto,
  EventDto,
  HistoryPageDto,
  InviteDto,
  KeyStatusDto,
  MemberDto,
  NetworkDto,
  PendingDto,
  PendingJoinDto,
  ServerDto,
  SettingsDto,
} from "./bindings";

export type * from "./bindings";

export type Unsubscribe = () => void;

export interface Backend {
  /** "tauri" or "mock" – shown in the About box and used by tests. */
  readonly kind: "tauri" | "mock";

  /** Subscribe to core events ("rainshadow://event"). Call the returned function to stop. */
  onEvent(handler: (e: EventDto) => void): Promise<Unsubscribe>;
  /** Native UI events ("rainshadow://app"): menu actions, notification click-through. */
  onAppEvent(handler: (e: AppEventDto) => void): Promise<Unsubscribe>;

  // app
  /** Call first: `startup_error` set → every other core call fails with kind "startup". */
  appInfo(): Promise<AppInfoDto>;
  /** Try opening the data dir again (after the other client quit). */
  retryStartup(): Promise<AppInfoDto>;
  /** Show the core data dir in Finder. */
  revealDataDir(): Promise<void>;
  /** Switch to another data dir (null = default) and start; only while startup failed. */
  useDataDir(path: string | null): Promise<AppInfoDto>;

  // encryption at rest (SPEC §9.1). Passcodes go in, never come back out.
  /** `app_info.locked`: unlock with the passcode and start. Rejects {kind:"wrong_passcode"}. */
  unlock(passcode: string): Promise<AppInfoDto>;
  /** Unlock with Touch ID (system prompt) and start. */
  unlockTouchId(): Promise<AppInfoDto>;
  encryptionStatus(): Promise<EncryptionDto>;
  enableEncryption(passcode: string): Promise<EncryptionDto>;
  changePasscode(old: string, next: string): Promise<EncryptionDto>;
  disableEncryption(passcode: string): Promise<EncryptionDto>;
  setTouchId(enabled: boolean): Promise<EncryptionDto>;
  /** Shared slash-command parser (rainshadow-commands). Rejects {kind:"usage"|"empty"}. */
  parseCommand(input: string): Promise<Command>;
  commandHelp(): Promise<Array<[string, string]>>;
  pollNow(): Promise<void>;
  /** GUI-only settings (app config dir). `setSettings` returns what was stored (clamped). */
  getSettings(): Promise<SettingsDto>;
  setSettings(settings: SettingsDto): Promise<SettingsDto>;
  /** The buffer on screen (null while a dialog covers it): no notifications for it. */
  setViewState(focusedBuffer: BufferRef | null): Promise<void>;

  // offline handling: sends to an unreachable server queue in core's outbox
  /** Queued messages, oldest first. */
  outbox(): Promise<PendingDto[]>;
  /** Reachability of every configured server (retry timing, queued counts). */
  connectivity(): Promise<ConnectivityDto[]>;
  /** Probe offline servers now and flush the outbox if they're back (results via events). */
  retryNow(): Promise<void>;
  /** Drop a queued or failed message for good (full msgid); a `line_removed` event follows. */
  discardPending(id: string): Promise<void>;
  /** Put a failed message back in the outbox: same id and place, pending again. */
  retryPending(id: string): Promise<void>;

  // servers: implicit, named by creation and invite links
  servers(): Promise<ServerDto[]>;

  // networks
  networks(): Promise<NetworkDto[]>;
  /** `link`: a single-use creation link from the server's owner (`rainshadow-server ticket`).
   *  A refused ticket rejects with kind "transport". Returns the new network's id. */
  createNetwork(link: string, name: string, nick: string): Promise<string>;
  /** Talks to the server (registers the invite key): can fail "offline". */
  createInvite(network: string): Promise<string>;
  joinNetwork(link: string, nick: string): Promise<void>;
  leaveNetwork(network: string): Promise<void>;
  pendingJoins(): Promise<PendingJoinDto[]>;
  cancelJoin(id: string): Promise<void>;
  invites(network: string): Promise<InviteDto[]>;
  revokeInvite(network: string, id: string): Promise<void>;
  setNick(network: string, nick: string): Promise<void>;
  setOp(network: string, nick: string, grant: boolean): Promise<void>;
  /** `/network kick`: remove someone from the whole network (ops only). */
  kickFromNetwork(network: string, nick: string, reason: string | null): Promise<void>;

  // channels
  listChannels(network: string): Promise<ChannelDto[]>;
  createChannel(network: string, name: string, closed: boolean): Promise<BufferRef>;
  /** Bare `#name`: join (or switch to) the open channel. `#name~tag`: switch to mine. */
  joinChannel(network: string, name: string): Promise<BufferRef>;
  /** Typed `#name` / `#name~tag` → one of my channels; `ambiguous_channel` lists candidates. */
  resolveChannel(network: string, input: string): Promise<BufferRef>;
  invite(channel: BufferRef, nick: string): Promise<void>;
  kick(channel: BufferRef, nick: string, reason: string | null): Promise<void>;
  part(buffer: BufferRef, reason: string | null): Promise<void>;
  setTopic(channel: BufferRef, topic: string): Promise<void>;
  /** Listed channels only, by their creator or a network op (`can_manage` in listChannels).
   *  Returns the same buffer (a channel is its group); a `buffer_renamed` event brings the new title. */
  renameChannel(channel: BufferRef, newName: string): Promise<BufferRef>;
  /** Invite-only: still listed, but `/join` is refused; members `/invite` people. */
  setChannelInviteOnly(channel: BufferRef, inviteOnly: boolean): Promise<void>;
  /** Sidebar group every member sees; null or "" = ungrouped. */
  setChannelGroup(channel: BufferRef, group: string | null): Promise<void>;

  // queries
  openQuery(network: string, nick: string): Promise<BufferRef>;

  // messages (msgids are full 64-hex; resolve prefixes with resolveMsgid)
  send(buffer: BufferRef, text: string, replyTo: string | null): Promise<string>;
  sendAction(buffer: BufferRef, text: string, replyTo: string | null): Promise<string>;
  edit(buffer: BufferRef, target: string, text: string): Promise<void>;
  react(buffer: BufferRef, target: string, emoji: string, remove: boolean): Promise<void>;

  // files (SPEC §8.8): the webview hands over bytes, never paths
  /** Encrypt + upload, then post. Needs the server (rejects `offline`). Resolves to the msgid. */
  sendFile(buffer: BufferRef, name: string, bytes: Uint8Array, caption: string, replyTo: string | null): Promise<string>;
  /** Bytes of an inline-showable image (sniffed PNG/JPEG/GIF/WebP, ≤ 16 MB); rejects `not_image`. */
  filePreview(buffer: BufferRef, id: string): Promise<ArrayBuffer>;
  /** Save to the Downloads folder (never overwriting); resolves to the path written. */
  saveFile(buffer: BufferRef, id: string): Promise<string>;
  /** Show a path `saveFile` returned in Finder. */
  revealFile(path: string): Promise<void>;

  // local state
  buffers(): Promise<BufferDto[]>;
  markRead(buffer: BufferRef): Promise<void>;
  /** Mark unread from message `from` (full msgid) on. */
  markUnread(buffer: BufferRef, from: string): Promise<void>;
  names(buffer: BufferRef): Promise<MemberDto[]>;
  whois(network: string, nick: string): Promise<MemberDto>;
  history(buffer: BufferRef, limit: number): Promise<ChatLineDto[]>;
  /** Older lines strictly before `before` (a seq; null = newest page). `before: null` in the result = start. */
  historyBefore(buffer: BufferRef, before: number | null, limit: number): Promise<HistoryPageDto>;
  /** Local history search, newest first; notices skipped; empty query rejected. */
  search(query: string, buffer: BufferRef | null, limit: number): Promise<ChatLineDto[]>;
  thread(buffer: BufferRef, root: string): Promise<ChatLineDto[]>;
  resolveMsgid(buffer: BufferRef, prefix: string): Promise<string>;

  // dev mode (SPEC §10.1): IDs, epochs and mailboxes; never secrets
  devInfo(network: string): Promise<DevNetworkDto>;
  /** Ask the server whether the network's write key may still write. */
  devCheckKey(network: string): Promise<KeyStatusDto>;
}

/** Stable string key for a buffer (Map keys, DOM ids, routing). */
export function bufferKey(b: BufferRef): string {
  switch (b.kind) {
    case "status":
      return "status";
    case "network":
      return `net:${b.network}`;
    case "channel":
      return `chan:${b.network}:${b.id}`;
    case "query":
      return `query:${b.network}:${b.peer}`;
  }
}

export function sameBuffer(a: BufferRef, b: BufferRef): boolean {
  return bufferKey(a) === bufferKey(b);
}

/** The network a buffer belongs to, if any. */
export function bufferNetwork(b: BufferRef): string | null {
  return b.kind === "status" ? null : b.network;
}

/** Largest file that can be shared (rainshadow_proto::files::MAX_FILE_SIZE). */
export const MAX_FILE_SIZE = 64_000_000;

/** `1.2 MB`, `340 KB`, `12 B` (decimal, like Finder; same as the TUI). */
export function humanSize(n: number): string {
  if (n < 1000) return `${n} B`;
  const units = ["KB", "MB", "GB"];
  let v = n / 1000;
  let u = 0;
  while (v >= 1000 && u < units.length - 1) {
    v /= 1000;
    u++;
  }
  return `${v < 10 ? v.toFixed(1) : v.toFixed(0)} ${units[u]}`;
}

/** Short msgid prefix as shown in the UI (6 hex, like the TUI). */
export function shortId(id: string): string {
  return id.slice(0, 6);
}
