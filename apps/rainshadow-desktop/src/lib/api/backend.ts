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
  BufferCatchUpDto,
  BufferDto,
  BufferRef,
  ChannelDto,
  CatchUpDto,
  ChatLineDto,
  ComparedMarkDto,
  Command,
  CommandEffectDto,
  ConnectivityDto,
  DevNetworkDto,
  DeviceDto,
  DeviceLinkRequestDto,
  EncryptionDto,
  EventDto,
  HistoryPageDto,
  HookDto,
  HistoryTransferDto,
  InviteDto,
  KeyStatusDto,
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

  // updates (src-tauri/src/update.rs): every build on main is a GitHub release
  /** What the last update check found, if one has run (later checks arrive as
   *  `update_checked`; a newer release also as `update_available`). */
  updateStatus(): Promise<UpdateCheckDto | null>;
  /** Ask GitHub now. Rejects {kind:"network"} when it can't be reached. */
  checkForUpdates(): Promise<UpdateCheckDto>;
  /** Open the newer release's page in the browser. */
  openUpdate(): Promise<void>;
  /** Switch to another data dir (null = default) and start; only while startup failed. */
  useDataDir(path: string | null): Promise<AppInfoDto>;

  // encryption at rest (SPEC §9.1). Passcodes go in, never come back out.
  /** `app_info.locked`: unlock with the passcode and start. Rejects {kind:"wrong_passcode"}. */
  unlock(passcode: string): Promise<AppInfoDto>;
  /** Unlock with Touch ID (system prompt) and start. */
  unlockTouchId(): Promise<AppInfoDto>;
  /** `app_info.needs_setup`: create the new data dir encrypted with `passcode` and start.
   *  Rejects {kind:"invalid"} for a short passcode. Touch ID is `setTouchId(true)` after. */
  setupEncryption(passcode: string): Promise<AppInfoDto>;
  /** `app_info.needs_setup`: start the new data dir in plaintext (the explicit opt-out). */
  skipEncryption(): Promise<AppInfoDto>;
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
  /**
   * `/server move`: the same server at a new URL; returns how many networks moved. `force`
   * lets the key check show the keys to a server too old for the hash probe.
   */
  moveServer(from: string, to: string, force: boolean): Promise<number>;

  // networks
  networks(): Promise<NetworkDto[]>;
  /** `link`: a single-use creation link from the server's owner (`rainshadow-server ticket`).
   *  A refused ticket rejects with kind "transport". Returns the new network's id. */
  createNetwork(link: string, name: string, nick: string): Promise<string>;
  /** Talks to the server (registers the invite key): can fail "offline". */
  createInvite(network: string): Promise<string>;
  joinNetwork(link: string, nick: string): Promise<void>;
  /** With recovery gating on and other devices of mine on it (SPEC §3.3), rejects with kind
   *  `recovery_key_required` until the recovery key is given. */
  leaveNetwork(network: string, recoveryKey?: string | null): Promise<void>;
  pendingJoins(): Promise<PendingJoinDto[]>;
  cancelJoin(id: string): Promise<void>;
  invites(network: string): Promise<InviteDto[]>;
  /** SPEC §3.2: a single-use link (30 minutes) adding another device to my identity here. */
  createDeviceLink(network: string): Promise<string>;
  /** On the new device: ask my other device to add this one (as `joinNetwork`, then pending).
   *  The pending join's `link_code` then says what to type on the other device. */
  addDevice(link: string): Promise<void>;
  /** On the linking device: admit the new device that shows `code` (SPEC §3.2); a device
   *  link adds nobody until then. Resolves to the network. */
  confirmDeviceLink(code: string): Promise<string>;
  /** Devices waiting on my device links for their code (`device_link_request` events). */
  deviceLinkRequests(): Promise<DeviceLinkRequestDto[]>;
  devices(network: string): Promise<DeviceDto[]>;
  /** Where my recovery binding has gating on (SPEC §3.3), rejects with kind
   *  `recovery_key_required` until the recovery key is given. */
  removeDevice(network: string, fingerprint: string, recoveryKey?: string | null): Promise<void>;
  setDeviceName(name: string): Promise<void>;
  // ----- account recovery (SPEC §3.3) -----
  recoveryStatus(): Promise<RecoveryStatusDto>;
  /** Makes the account's recovery key and returns it, to show once. Nothing stores it. */
  recoverySetup(): Promise<string>;
  /** Replaces the recovery key (needs the old one); returns the new one, to show once. */
  recoveryRotate(oldKey: string): Promise<string>;
  /** Whether removing a device takes the key; re-signs existing bindings, which takes the key
   *  (`recovery_key_required` until given). */
  setRecoveryGating(on: boolean, recoveryKey?: string | null): Promise<void>;
  /** A single-use link (7 days) for a member who lost every device. Any member may make one. */
  createRecoveryLink(network: string, nick: string): Promise<string>;
  /** On the new device: take back the identity in a recovery link (as `joinNetwork`, then pending). */
  recoverNetwork(link: string, recoveryKey: string | null, nick: string): Promise<void>;
  /** Drop the recovery key held in memory since it was typed. */
  forgetRecoveryKey(): Promise<void>;
  /** Stop suggesting a recovery key on this device (`recovery_suggested`, `suggested`). */
  skipRecovery(): Promise<void>;
  /** Ask another of my devices for `days` of history; it arrives as `history_changed`. */
  requestHistory(buffer: BufferRef, days: number): Promise<void>;
  /** History owed to, or sent to, my other devices from this one (this run); `history_transfer`
   *  events keep it current. The device link sheet and quitting warn while any is still going out. */
  historyTransfers(): Promise<HistoryTransferDto[]>;
  /** Quit the app (tauri only; a no-op in the browser). Callers warn first while history for a
   *  newly linked device is still going out (`AppState.requestQuit`). */
  quit(): Promise<void>;
  revokeInvite(network: string, id: string): Promise<void>;
  setNick(network: string, nick: string): Promise<void>;
  // avatars (SPEC §8.14): one picture for every network
  /** Set my picture from a picked file's bytes (PNG/JPEG/GIF/WebP; the core shrinks it to a
   *  small square). The webview hands over bytes, never a path. */
  setAvatar(bytes: Uint8Array): Promise<void>;
  /** Back to the default picture. */
  clearAvatar(): Promise<void>;
  /** My picture's content ID, or null for the default. */
  myAvatar(): Promise<string | null>;
  /** A picture's bytes by its content ID (`MemberDto.avatar`). */
  avatarImage(id: string): Promise<ArrayBuffer>;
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
  /** `/hook add <name>` (SPEC §8.12): make a webhook into this channel; returns its link, a
   *  bearer capability for whatever will post. Creator or op in a listed channel; any member
   *  in a secret one. */
  hookAdd(channel: BufferRef, name: string): Promise<string>;
  /** `/hook list`: the channel's webhooks. */
  hooks(channel: BufferRef): Promise<HookDto[]>;
  /** `/hook link <name>`: the link again; only on the device that made the hook. */
  hookLink(channel: BufferRef, name: string): Promise<string>;
  /** `/hook remove <name>`: revoke it (its maker, the channel's creator or an op). */
  hookRemove(channel: BufferRef, name: string): Promise<void>;
  /** Listed channels only, by their creator or a network op (`can_manage` in listChannels).
   *  Returns the same buffer (a channel is its group); a `buffer_renamed` event brings the new title. */
  renameChannel(channel: BufferRef, newName: string): Promise<BufferRef>;
  /** Invite-only: still listed, but `/join` is refused; members `/invite` people. */
  setChannelInviteOnly(channel: BufferRef, inviteOnly: boolean): Promise<void>;
  /** Sidebar group every member sees; null or "" = ungrouped. */
  setChannelGroup(channel: BufferRef, group: string | null): Promise<void>;

  // my sidebar layout (SPEC §8.10): private, on all my devices; buffer_updated / network_updated
  // events bring each new `section` and `sort`
  /** Into my section `section` ("" = the unnamed one at the top; a new name makes a section),
   *  before `before` if that's in the same section, else last. */
  moveChannel(channel: BufferRef, section: string, before: BufferRef | null): Promise<void>;
  /** One place up or down, into the next section past either end of its own. */
  stepChannel(channel: BufferRef, up: boolean): Promise<void>;
  moveSection(network: string, name: string, before: string | null): Promise<void>;
  stepSection(network: string, name: string, up: boolean): Promise<void>;
  /** To another section's name (or ""): its channels join that one. */
  renameSection(network: string, from: string, to: string): Promise<void>;
  /** Back to the shared groups. */
  resetLayout(network: string): Promise<void>;
  moveNetwork(network: string, before: string | null): Promise<void>;
  stepNetwork(network: string, up: boolean): Promise<void>;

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
  /** Bytes of a playable audio file (sniffed MP3/AAC/M4A/Ogg/WAV/FLAC); rejects `not_media`. Only on play. */
  fileMedia(buffer: BufferRef, id: string): Promise<ArrayBuffer>;
  /** Bytes of a PDF to preview (sniffed `%PDF-`, ≤ 16 MB); rejects `not_pdf`. */
  filePdf(buffer: BufferRef, id: string): Promise<ArrayBuffer>;
  /** Open a path `saveFile` returned with its default app; rejects `not_permitted` for apps/scripts. */
  openFile(path: string): Promise<void>;
  /** Open an http(s) link from a message in the browser; any other scheme rejects `invalid`. */
  openLink(url: string): Promise<void>;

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

  // phase R (REDESIGN §11, C14–C21): local-only core additions, no protocol change.
  /** C14: every buffer with something new (up to `limit` lines each) and every for-you line. */
  catchUp(limit: number): Promise<CatchUpDto>;
  /** C14: one buffer since a position (null = its read position). */
  since(buffer: BufferRef, sinceSeq: number | null, limit: number): Promise<BufferCatchUpDto>;
  /** "Done here" (one network) / "Mark all read" (null). This Mac only. */
  markAllRead(network: string | null): Promise<void>;
  /** C15: follow / unfollow a thread (by its root); auto-follow happens in core. */
  followThread(buffer: BufferRef, msg: string): Promise<ThreadSummaryDto>;
  unfollowThread(buffer: BufferRef, msg: string): Promise<ThreadSummaryDto>;
  /** The thread's new replies were seen (thread panel open). */
  markThreadRead(buffer: BufferRef, msg: string): Promise<void>;
  threadSummaries(buffer: BufferRef): Promise<ThreadSummaryDto[]>;
  threadSummary(buffer: BufferRef, msg: string): Promise<ThreadSummaryDto>;
  followedThreads(): Promise<ThreadSummaryDto[]>;
  /** C17: how loud a buffer is. */
  setNotify(buffer: BufferRef, level: NotifyLevelDto): Promise<void>;
  /** C17: extra words that count as mentions on a network; each returns the new list. */
  addHighlight(network: string, word: string): Promise<string[]>;
  removeHighlight(network: string, word: string): Promise<string[]>;
  highlights(network: string): Promise<string[]>;
  /** C18: I compared fingerprints with them (this Mac only); returns them with the mark. */
  markCompared(network: string, nick: string): Promise<MemberDto>;
  unmarkCompared(network: string, nick: string): Promise<void>;
  comparedMarks(network: string): Promise<ComparedMarkDto[]>;
  /** C20: an invite with a local note (never in the link or sent anywhere). */
  createInviteWithNote(network: string, note: string | null): Promise<string>;
  setInviteNote(network: string, id: string, note: string | null): Promise<void>;
  /** C21: what happened to a line (sealed, taken by the server, held until). */
  messagePath(buffer: BufferRef, id: string): Promise<MessagePathDto>;
  /** C19: the command receipt for `name` (`kick`, `network kick`) with argument values from
   *  `vars` (`nick`, `chan`, `network`, `word`, `emoji`); null = no catalog text (show the
   *  signature and usage only). */
  commandEffect(name: string, vars: Array<[string, string]>): Promise<CommandEffectDto | null>;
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
